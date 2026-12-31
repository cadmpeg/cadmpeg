// SPDX-License-Identifier: Apache-2.0
//! Seven grouped application-level relationship checks from `#5800`, mapped
//! explicitly onto MIM Part 21 populations. ARM rules are never executed
//! directly against Part 21 instances.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use crate::parse::Exchange;

use super::super::{RecordExt, ValueExt};
use super::{
    param, path_of, record_has_any_entity, ref_list_param, ref_param, sorted_entity_ids, str_param,
    FindingEmitter, RuleOutcome,
};

/// 1. ID uniqueness & dated applicability:
/// - Duplicate product, document, and requirement IDs within each kind separately
/// - Parent-scoped version (`PRODUCT_DEFINITION_FORMATION`) and view
///   (`PRODUCT_DEFINITION`) uniqueness
/// - Dated vs undated configuration effectivity applicability
pub(super) fn check_id_uniqueness_and_effectivity(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    // Product, document, and requirement IDs checked separately per kind.
    check_unique_ids_for_entity(exchange, out, "PRODUCT", "app_id_uniqueness_product", 0);
    check_unique_ids_for_entity(exchange, out, "DOCUMENT", "app_id_uniqueness_document", 0);
    check_unique_ids_for_entity(
        exchange,
        out,
        "REQUIREMENT",
        "app_id_uniqueness_requirement",
        0,
    );

    // Parent-scoped version uniqueness: (of_product, id)
    check_scoped_unique_ids(
        exchange,
        out,
        "PRODUCT_DEFINITION_FORMATION",
        "app_id_uniqueness_version_scoped",
        2,
        0,
    );
    // Parent-scoped product view uniqueness: (formation, id)
    check_scoped_unique_ids(
        exchange,
        out,
        "PRODUCT_DEFINITION",
        "app_id_uniqueness_view_scoped",
        2,
        0,
    );

    // Dated vs undated configuration effectivity applicability
    let cfg_ids = sorted_entity_ids(exchange, "CONFIGURATION_EFFECTIVITY");
    let dated_ids = sorted_entity_ids(exchange, "DATED_EFFECTIVITY");
    if cfg_ids.is_empty() && dated_ids.is_empty() {
        out.emit(
            "app_effectivity_dated_applicability",
            "CONFIGURATION_EFFECTIVITY",
            RuleOutcome::EmptyPopulation,
            "no CONFIGURATION_EFFECTIVITY or DATED_EFFECTIVITY instances in exchange",
        );
    } else {
        for id in cfg_ids {
            let Some(record) = exchange.records().get(id) else {
                continue;
            };
            let is_dated = record.partial("DATED_EFFECTIVITY").is_some();
            if is_dated {
                out.emit(
                    "app_effectivity_dated_applicability",
                    path_of("CONFIGURATION_EFFECTIVITY", id),
                    RuleOutcome::Pass,
                    "configuration effectivity carries DATED_EFFECTIVITY scope",
                );
            } else {
                out.emit(
                    "app_effectivity_dated_applicability",
                    path_of("CONFIGURATION_EFFECTIVITY", id),
                    RuleOutcome::Fail,
                    "configuration effectivity lacks dated applicability scope (undated)",
                );
            }
        }
    }
}

fn check_unique_ids_for_entity(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
    entity: &str,
    rule: &str,
    id_index: usize,
) {
    let ids = sorted_entity_ids(exchange, entity);
    if ids.is_empty() {
        out.emit(
            rule,
            entity,
            RuleOutcome::EmptyPopulation,
            format!("no {entity} instances in exchange"),
        );
        return;
    }
    let mut seen: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for rec_id in ids {
        let Some(record) = exchange.records().get(rec_id) else {
            continue;
        };
        if let Some(text_id) = str_param(exchange, record, entity, id_index) {
            if !text_id.is_empty() {
                seen.entry(text_id).or_default().push(rec_id);
            }
        }
    }
    let mut found_dup = false;
    for (text_id, group) in &seen {
        if group.len() > 1 {
            found_dup = true;
            let pair = group
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.emit(
                rule,
                path_of(entity, group[0]),
                RuleOutcome::Fail,
                format!("duplicate {entity} id '{text_id}' across conflicting instances [{pair}]"),
            );
        }
    }
    if !found_dup {
        out.emit(
            rule,
            entity,
            RuleOutcome::Pass,
            format!("all {} distinct {entity} id(s) are unique", seen.len()),
        );
    }
}

fn check_scoped_unique_ids(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
    entity: &str,
    rule: &str,
    parent_index: usize,
    id_index: usize,
) {
    let ids = sorted_entity_ids(exchange, entity);
    if ids.is_empty() {
        out.emit(
            rule,
            entity,
            RuleOutcome::EmptyPopulation,
            format!("no {entity} instances in exchange"),
        );
        return;
    }
    let mut seen: BTreeMap<(u64, String), Vec<u64>> = BTreeMap::new();
    for rec_id in ids {
        let Some(record) = exchange.records().get(rec_id) else {
            continue;
        };
        let Some(parent_id) = ref_param(record, entity, parent_index) else {
            continue;
        };
        if let Some(text_id) = str_param(exchange, record, entity, id_index) {
            if !text_id.is_empty() {
                seen.entry((parent_id, text_id)).or_default().push(rec_id);
            }
        }
    }
    let mut found_dup = false;
    for ((parent_id, text_id), group) in &seen {
        if group.len() > 1 {
            found_dup = true;
            let pair = group
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.emit(
                rule,
                format!("parent#{parent_id}/{entity}#{}", group[0]),
                RuleOutcome::Fail,
                format!(
                    "duplicate scoped {entity} id '{text_id}' under parent #{parent_id}: [{pair}]"
                ),
            );
        }
    }
    if !found_dup {
        out.emit(
            rule,
            entity,
            RuleOutcome::Pass,
            format!("all {} parent-scoped {entity} id(s) are unique", seen.len()),
        );
    }
}

/// 2. Specialized link type preservation.
///
/// Detects substitution of a generic object or incompatible substance type at
/// part view, document version/definition, information product version, and
/// substance version/view positions independently.
pub(super) fn check_specialized_links(exchange: &Exchange, out: &mut FindingEmitter<'_>) {
    let link_ids = sorted_entity_ids(exchange, "SPECIALIZED_LINK_CHECK");
    let dpe_ids = sorted_entity_ids(exchange, "DOCUMENT_PRODUCT_EQUIVALENCE");
    let prpc_ids = sorted_entity_ids(exchange, "PRODUCT_RELATED_PRODUCT_CATEGORY");

    let mut evaluated = false;

    for id in dpe_ids {
        evaluated = true;
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let doc_ref = ref_param(record, "DOCUMENT_PRODUCT_EQUIVALENCE", 2);
        let prod_ref = ref_param(record, "DOCUMENT_PRODUCT_EQUIVALENCE", 3);
        let doc_ok = doc_ref
            .and_then(|r| exchange.records().get(r))
            .is_some_and(|r| {
                record_has_any_entity(
                    r,
                    &["DOCUMENT", "DOCUMENT_FILE", "DOCUMENT_REPRESENTATION_TYPE"],
                )
            });
        let prod_ok = prod_ref
            .and_then(|r| exchange.records().get(r))
            .is_some_and(|r| {
                record_has_any_entity(
                    r,
                    &[
                        "PRODUCT",
                        "PRODUCT_DEFINITION_FORMATION",
                        "PRODUCT_DEFINITION",
                    ],
                )
            });
        if doc_ok && prod_ok {
            out.emit(
                "app_specialized_link_document",
                path_of("DOCUMENT_PRODUCT_EQUIVALENCE", id),
                RuleOutcome::Pass,
                "document-product equivalence preserves specialized document and product ends",
            );
        } else {
            out.emit(
                "app_specialized_link_document",
                path_of("DOCUMENT_PRODUCT_EQUIVALENCE", id),
                RuleOutcome::Fail,
                format!(
                    "specialized link type lost on DOCUMENT_PRODUCT_EQUIVALENCE (doc_ok={doc_ok}, prod_ok={prod_ok})"
                ),
            );
        }
    }

    // Check specialized links encoded via PRODUCT_RELATED_PRODUCT_CATEGORY
    // for part, document, information, and substance product classifications.
    for id in prpc_ids {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let category = str_param(exchange, record, "PRODUCT_RELATED_PRODUCT_CATEGORY", 0)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let members = ref_list_param(record, "PRODUCT_RELATED_PRODUCT_CATEGORY", 2);
        if category.contains("substance")
            || category.contains("part")
            || category.contains("information")
            || category.contains("document")
        {
            evaluated = true;
            for member_id in members {
                let Some(member) = exchange.records().get(member_id) else {
                    out.emit(
                        "app_specialized_link_category",
                        path_of("PRODUCT_RELATED_PRODUCT_CATEGORY", id),
                        RuleOutcome::Fail,
                        format!("category '{category}' references missing member #{member_id}"),
                    );
                    continue;
                };
                let valid = if category.contains("substance") {
                    record_has_any_entity(
                        member,
                        &[
                            "PRODUCT",
                            "PRODUCT_DEFINITION_FORMATION",
                            "PRODUCT_DEFINITION",
                        ],
                    ) && !record_has_any_entity(member, &["DOCUMENT", "GENERIC_OBJECT", "GROUP"])
                } else if category.contains("document") {
                    record_has_any_entity(member, &["DOCUMENT", "DOCUMENT_FILE", "PRODUCT"])
                        && !record_has_any_entity(member, &["GENERIC_OBJECT", "GROUP"])
                } else {
                    record_has_any_entity(
                        member,
                        &[
                            "PRODUCT",
                            "PRODUCT_DEFINITION_FORMATION",
                            "PRODUCT_DEFINITION",
                        ],
                    ) && !record_has_any_entity(member, &["GENERIC_OBJECT", "GROUP"])
                };
                if valid {
                    out.emit(
                        "app_specialized_link_category",
                        format!(
                            "{}->member#{member_id}",
                            path_of("PRODUCT_RELATED_PRODUCT_CATEGORY", id)
                        ),
                        RuleOutcome::Pass,
                        format!("specialized '{category}' link preserved for #{member_id}"),
                    );
                } else {
                    out.emit(
                        "app_specialized_link_category",
                        format!("{}->member#{member_id}", path_of("PRODUCT_RELATED_PRODUCT_CATEGORY", id)),
                        RuleOutcome::Fail,
                        format!(
                            "generic or incompatible type substituted for specialized '{category}' link at #{member_id}"
                        ),
                    );
                }
            }
        }
    }

    // Check explicit typed link records if present.
    for id in link_ids {
        evaluated = true;
        out.emit(
            "app_specialized_link_preservation",
            path_of("SPECIALIZED_LINK_CHECK", id),
            RuleOutcome::Unevaluated,
            "custom SPECIALIZED_LINK_CHECK has no standard MIM mapping",
        );
    }

    if !evaluated {
        out.emit(
            "app_specialized_link_preservation",
            "DOCUMENT_PRODUCT_EQUIVALENCE|PRODUCT_RELATED_PRODUCT_CATEGORY",
            RuleOutcome::EmptyPopulation,
            "no specialized part/document/information/substance links in exchange",
        );
    }
}

/// 3. Rule & software product chains.
///
/// Checks typed rule version, associated software definition, software
/// version, and software definition independently while keeping expressions inert.
pub(super) fn check_rule_and_software_chains(exchange: &Exchange, out: &mut FindingEmitter<'_>) {
    let mut evaluated = false;

    for rule_ver_id in sorted_entity_ids(exchange, "RULE_VERSION") {
        evaluated = true;
        let Some(record) = exchange.records().get(rule_ver_id) else {
            continue;
        };
        let product_ref = ref_param(record, "PRODUCT_DEFINITION_FORMATION", 2)
            .or_else(|| ref_param(record, "RULE_VERSION", 2));
        let ok = product_ref
            .and_then(|id| exchange.records().get(id))
            .is_some_and(|r| record_has_any_entity(r, &["RULE_PRODUCT", "PRODUCT"]));
        out.emit(
            "app_rule_version_chain",
            path_of("RULE_VERSION", rule_ver_id),
            if ok {
                RuleOutcome::Pass
            } else {
                RuleOutcome::Fail
            },
            if ok {
                "RULE_VERSION links to typed rule product (expression kept inert)"
            } else {
                "RULE_VERSION missing or incompatible associated product"
            },
        );
    }

    for rule_def_id in sorted_entity_ids(exchange, "RULE_DEFINITION") {
        evaluated = true;
        let Some(record) = exchange.records().get(rule_def_id) else {
            continue;
        };
        let version_ref = ref_param(record, "PRODUCT_DEFINITION", 2)
            .or_else(|| ref_param(record, "RULE_DEFINITION", 2));
        let ok = version_ref
            .and_then(|id| exchange.records().get(id))
            .is_some_and(|r| record_has_any_entity(r, &["RULE_VERSION"]));
        out.emit(
            "app_rule_definition_chain",
            path_of("RULE_DEFINITION", rule_def_id),
            if ok {
                RuleOutcome::Pass
            } else {
                RuleOutcome::Fail
            },
            if ok {
                "RULE_DEFINITION links to typed RULE_VERSION (expression kept inert)"
            } else {
                "RULE_DEFINITION broken or generic version link"
            },
        );
    }

    for sw_ver_id in sorted_entity_ids(exchange, "SOFTWARE_VERSION") {
        evaluated = true;
        let Some(record) = exchange.records().get(sw_ver_id) else {
            continue;
        };
        let prod_ref = ref_param(record, "PRODUCT_DEFINITION_FORMATION", 2)
            .or_else(|| ref_param(record, "SOFTWARE_VERSION", 2));
        let ok = prod_ref
            .and_then(|id| exchange.records().get(id))
            .is_some_and(|r| record_has_any_entity(r, &["SOFTWARE_PRODUCT", "PRODUCT"]));
        out.emit(
            "app_software_version_chain",
            path_of("SOFTWARE_VERSION", sw_ver_id),
            if ok {
                RuleOutcome::Pass
            } else {
                RuleOutcome::Fail
            },
            if ok {
                "SOFTWARE_VERSION links to typed software product"
            } else {
                "SOFTWARE_VERSION broken or incompatible product link"
            },
        );
    }

    for sw_def_id in sorted_entity_ids(exchange, "SOFTWARE_DEFINITION") {
        evaluated = true;
        let Some(record) = exchange.records().get(sw_def_id) else {
            continue;
        };
        let ver_ref = ref_param(record, "PRODUCT_DEFINITION", 2)
            .or_else(|| ref_param(record, "SOFTWARE_DEFINITION", 2));
        let ok = ver_ref
            .and_then(|id| exchange.records().get(id))
            .is_some_and(|r| record_has_any_entity(r, &["SOFTWARE_VERSION"]));
        out.emit(
            "app_software_definition_chain",
            path_of("SOFTWARE_DEFINITION", sw_def_id),
            if ok {
                RuleOutcome::Pass
            } else {
                RuleOutcome::Fail
            },
            if ok {
                "SOFTWARE_DEFINITION links to typed SOFTWARE_VERSION"
            } else {
                "SOFTWARE_DEFINITION broken or generic version link"
            },
        );
    }

    for rel_id in sorted_entity_ids(exchange, "PRODUCT_DEFINITION_RELATIONSHIP") {
        let Some(record) = exchange.records().get(rel_id) else {
            continue;
        };
        let name = str_param(exchange, record, "PRODUCT_DEFINITION_RELATIONSHIP", 1)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.contains("rule_software") || name.contains("associated software") {
            evaluated = true;
            let relating = ref_param(record, "PRODUCT_DEFINITION_RELATIONSHIP", 3)
                .and_then(|id| exchange.records().get(id));
            let related = ref_param(record, "PRODUCT_DEFINITION_RELATIONSHIP", 4)
                .and_then(|id| exchange.records().get(id));
            let ok = relating.is_some_and(|r| record_has_any_entity(r, &["RULE_DEFINITION"]))
                && related.is_some_and(|r| record_has_any_entity(r, &["SOFTWARE_DEFINITION"]));
            out.emit(
                "app_rule_software_association",
                path_of("PRODUCT_DEFINITION_RELATIONSHIP", rel_id),
                if ok {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if ok {
                    "rule-to-software association preserves RULE_DEFINITION -> SOFTWARE_DEFINITION"
                } else {
                    "rule-to-software association lost typed RULE_DEFINITION or SOFTWARE_DEFINITION end"
                },
            );
        }
    }

    if !evaluated {
        out.emit(
            "app_rule_and_software_chains",
            "RULE_VERSION|RULE_DEFINITION|SOFTWARE_VERSION|SOFTWARE_DEFINITION",
            RuleOutcome::EmptyPopulation,
            "no rule or software product chain instances in exchange",
        );
    }
}

/// 4. Lifecycle stage & domain contexts.
///
/// Checks primary lifecycle stage vs primary domain independently on
/// `PRODUCT_DEFINITION_CONTEXT`, and nominal model stage consistency on
/// `PRODUCT_DEFINITION` / `REPRESENTATION_CONTEXT`.
pub(super) fn check_lifecycle_and_domain_contexts(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let ctx_ids = sorted_entity_ids(exchange, "PRODUCT_DEFINITION_CONTEXT");
    if ctx_ids.is_empty() {
        out.emit(
            "app_lifecycle_and_domain_contexts",
            "PRODUCT_DEFINITION_CONTEXT",
            RuleOutcome::EmptyPopulation,
            "no PRODUCT_DEFINITION_CONTEXT instances in exchange",
        );
        return;
    }

    let mut stage_by_ctx: BTreeMap<u64, String> = BTreeMap::new();
    let mut domain_by_ctx: BTreeMap<u64, String> = BTreeMap::new();

    for ctx_id in ctx_ids {
        let Some(record) = exchange.records().get(ctx_id) else {
            continue;
        };
        let stage = str_param(exchange, record, "PRODUCT_DEFINITION_CONTEXT", 2)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let app_ctx_id = ref_param(record, "PRODUCT_DEFINITION_CONTEXT", 1);
        let domain = app_ctx_id
            .and_then(|id| exchange.records().get(id))
            .and_then(|r| str_param(exchange, r, "APPLICATION_CONTEXT", 0))
            .unwrap_or_default()
            .to_ascii_lowercase();
        stage_by_ctx.insert(ctx_id, stage.clone());
        domain_by_ctx.insert(ctx_id, domain.clone());

        let stage_ok = !stage.is_empty();
        let domain_ok = !domain.is_empty();
        if !stage_ok {
            out.emit(
                "app_lifecycle_stage_context",
                path_of("PRODUCT_DEFINITION_CONTEXT", ctx_id),
                RuleOutcome::Fail,
                "PRODUCT_DEFINITION_CONTEXT has empty lifecycle stage",
            );
        }
        if !domain_ok {
            out.emit(
                "app_domain_context",
                path_of("PRODUCT_DEFINITION_CONTEXT", ctx_id),
                RuleOutcome::Fail,
                "PRODUCT_DEFINITION_CONTEXT links to empty or missing APPLICATION_CONTEXT domain",
            );
        }
    }

    // Compare distinct lifecycle stages and domains across design/semantic/presentation contexts.
    let distinct_stages: BTreeSet<&str> = stage_by_ctx.values().map(String::as_str).collect();
    let distinct_domains: BTreeSet<&str> = domain_by_ctx.values().map(String::as_str).collect();
    if distinct_stages.len() > 1 {
        let list: Vec<&str> = distinct_stages.into_iter().collect();
        out.emit(
            "app_lifecycle_stage_context",
            "PRODUCT_DEFINITION_CONTEXT",
            RuleOutcome::Fail,
            format!(
                "divergent lifecycle stages across contexts: [{}]",
                list.join(", ")
            ),
        );
    } else {
        out.emit(
            "app_lifecycle_stage_context",
            "PRODUCT_DEFINITION_CONTEXT",
            RuleOutcome::Pass,
            "lifecycle stage is consistent across all PRODUCT_DEFINITION_CONTEXT instances",
        );
    }

    if distinct_domains.len() > 1 {
        let list: Vec<&str> = distinct_domains.into_iter().collect();
        out.emit(
            "app_domain_context",
            "APPLICATION_CONTEXT",
            RuleOutcome::Fail,
            format!(
                "divergent application domains across contexts: [{}]",
                list.join(", ")
            ),
        );
    } else {
        out.emit(
            "app_domain_context",
            "APPLICATION_CONTEXT",
            RuleOutcome::Pass,
            "application domain is consistent across all APPLICATION_CONTEXT instances",
        );
    }
}

/// 5. Occurrence defining view & usage relationships.
///
/// Detects orphan occurrence (last incoming usage removed), incompatible
/// defining end, and incompatible occurrence end independently.
pub(super) fn check_occurrence_defining_view_and_usage(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let occurrences = sorted_entity_ids(exchange, "PRODUCT_DEFINITION_OCCURRENCE");
    let usages = sorted_entity_ids(exchange, "NEXT_ASSEMBLY_USAGE_OCCURRENCE");
    if occurrences.is_empty() && usages.is_empty() {
        out.emit(
            "app_occurrence_defining_view_and_usage",
            "PRODUCT_DEFINITION_OCCURRENCE|NEXT_ASSEMBLY_USAGE_OCCURRENCE",
            RuleOutcome::EmptyPopulation,
            "no occurrence or usage instances in exchange",
        );
        return;
    }

    let mut incoming_usage_count: BTreeMap<u64, usize> = BTreeMap::new();
    for usage_id in &usages {
        let Some(record) = exchange.records().get(*usage_id) else {
            continue;
        };
        let relating = ref_param(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 3)
            .or_else(|| ref_param(record, "PRODUCT_DEFINITION_USAGE", 3))
            .or_else(|| ref_param(record, "PRODUCT_DEFINITION_RELATIONSHIP", 3));
        let related = ref_param(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 4)
            .or_else(|| ref_param(record, "PRODUCT_DEFINITION_USAGE", 4))
            .or_else(|| ref_param(record, "PRODUCT_DEFINITION_RELATIONSHIP", 4));

        if let Some(rel_id) = related {
            let count = incoming_usage_count.entry(rel_id).or_default();
            *count = count.checked_add(1).unwrap_or(*count);
        }

        let relating_ok = relating
            .and_then(|id| exchange.records().get(id))
            .is_some_and(|r| record_has_any_entity(r, &["PRODUCT_DEFINITION"]));
        let related_ok = related
            .and_then(|id| exchange.records().get(id))
            .is_some_and(|r| {
                record_has_any_entity(r, &["PRODUCT_DEFINITION", "PRODUCT_DEFINITION_OCCURRENCE"])
            });

        if relating_ok {
            out.emit(
                "app_occurrence_defining_end",
                path_of("NEXT_ASSEMBLY_USAGE_OCCURRENCE", *usage_id),
                RuleOutcome::Pass,
                "usage defining end is a valid PRODUCT_DEFINITION",
            );
        } else {
            out.emit(
                "app_occurrence_defining_end",
                path_of("NEXT_ASSEMBLY_USAGE_OCCURRENCE", *usage_id),
                RuleOutcome::Fail,
                "usage defining end (relating) is missing or not a PRODUCT_DEFINITION",
            );
        }

        if related_ok {
            out.emit(
                "app_occurrence_occurrence_end",
                path_of("NEXT_ASSEMBLY_USAGE_OCCURRENCE", *usage_id),
                RuleOutcome::Pass,
                "usage occurrence end is compatible",
            );
        } else {
            out.emit(
                "app_occurrence_occurrence_end",
                path_of("NEXT_ASSEMBLY_USAGE_OCCURRENCE", *usage_id),
                RuleOutcome::Fail,
                "usage occurrence end (related) is missing or incompatible",
            );
        }
    }

    for occ_id in occurrences {
        if incoming_usage_count.get(&occ_id).copied().unwrap_or(0) == 0 {
            out.emit(
                "app_occurrence_orphan",
                path_of("PRODUCT_DEFINITION_OCCURRENCE", occ_id),
                RuleOutcome::Fail,
                "orphan occurrence: no incoming usage relationship references this instance",
            );
        } else {
            out.emit(
                "app_occurrence_orphan",
                path_of("PRODUCT_DEFINITION_OCCURRENCE", occ_id),
                RuleOutcome::Pass,
                "occurrence has at least one incoming usage relationship",
            );
        }
    }
}

/// 6. Address, person-in-organization, entity prefix, and acyclic feature graph.
///
/// Localizes unused address, unassigned person, duplicate/extra entity prefix,
/// and back-edge cycle in the feature graph (stopping safely via bounded DFS).
pub(super) fn check_address_person_prefix_and_feature_graph(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    // Unused address check
    let addr_ids = sorted_entity_ids(exchange, "ADDRESS");
    if addr_ids.is_empty() {
        out.emit(
            "app_unused_address",
            "ADDRESS",
            RuleOutcome::EmptyPopulation,
            "no ADDRESS instances in exchange",
        );
    } else {
        let mut used = BTreeSet::new();
        for (_id, record) in exchange.entities("APPLIED_ADDRESS_ASSIGNMENT") {
            if let Some(addr_id) = ref_param(record, "APPLIED_ADDRESS_ASSIGNMENT", 0)
                .or_else(|| ref_param(record, "ADDRESS_ASSIGNMENT", 0))
            {
                used.insert(addr_id);
            }
        }
        for addr_id in addr_ids {
            out.emit(
                "app_unused_address",
                path_of("ADDRESS", addr_id),
                if used.contains(&addr_id) {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if used.contains(&addr_id) {
                    "address is assigned via APPLIED_ADDRESS_ASSIGNMENT"
                } else {
                    "unused ADDRESS: no APPLIED_ADDRESS_ASSIGNMENT references this instance"
                },
            );
        }
    }

    // Unassigned person check
    let person_ids = sorted_entity_ids(exchange, "PERSON");
    if person_ids.is_empty() {
        out.emit(
            "app_unassigned_person",
            "PERSON",
            RuleOutcome::EmptyPopulation,
            "no PERSON instances in exchange",
        );
    } else {
        let mut assigned_people = BTreeSet::new();
        for (_id, record) in exchange.entities("PERSON_AND_ORGANIZATION") {
            if let Some(p_id) = ref_param(record, "PERSON_AND_ORGANIZATION", 0) {
                assigned_people.insert(p_id);
            }
        }
        for person_id in person_ids {
            out.emit(
                "app_unassigned_person",
                path_of("PERSON", person_id),
                if assigned_people.contains(&person_id) {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if assigned_people.contains(&person_id) {
                    "person is assigned to an organization"
                } else {
                    "unassigned PERSON: no PERSON_AND_ORGANIZATION references this instance"
                },
            );
        }
    }

    // Duplicate/extra entity prefix check on ID_ATTRIBUTE
    let id_attr_ids = sorted_entity_ids(exchange, "ID_ATTRIBUTE");
    if id_attr_ids.is_empty() {
        out.emit(
            "app_entity_prefix_uniqueness",
            "ID_ATTRIBUTE",
            RuleOutcome::EmptyPopulation,
            "no ID_ATTRIBUTE instances in exchange",
        );
    } else {
        let mut by_item: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for id in id_attr_ids {
            let Some(record) = exchange.records().get(id) else {
                continue;
            };
            let prefix = str_param(exchange, record, "ID_ATTRIBUTE", 0).unwrap_or_default();
            if let Some(item_id) = ref_param(record, "ID_ATTRIBUTE", 1) {
                by_item.entry(item_id).or_default().push(prefix);
            }
        }
        let mut had_extra = false;
        for (item_id, prefixes) in &by_item {
            if prefixes.len() > 1 {
                had_extra = true;
                out.emit(
                    "app_entity_prefix_uniqueness",
                    format!("item#{item_id}"),
                    RuleOutcome::Fail,
                    format!(
                        "extra entity prefix(es) on #{item_id}: {} prefixes [{}]",
                        prefixes.len(),
                        prefixes.join(", ")
                    ),
                );
            }
        }
        if !had_extra {
            out.emit(
                "app_entity_prefix_uniqueness",
                "ID_ATTRIBUTE",
                RuleOutcome::Pass,
                "every attributed item carries at most one entity prefix",
            );
        }
    }

    // Acyclic feature graph check with bounded DFS (safe cycle termination).
    check_acyclic_graph(
        exchange,
        out,
        "SHAPE_ASPECT_RELATIONSHIP",
        2,
        3,
        "app_acyclic_feature_graph",
    );
}

fn check_acyclic_graph(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
    edge_entity: &str,
    from_idx: usize,
    to_idx: usize,
    rule: &str,
) {
    let edge_ids = sorted_entity_ids(exchange, edge_entity);
    if edge_ids.is_empty() {
        out.emit(
            rule,
            edge_entity,
            RuleOutcome::EmptyPopulation,
            format!("no {edge_entity} instances in exchange"),
        );
        return;
    }

    let mut adjacency: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut nodes = BTreeSet::new();
    for edge_id in edge_ids {
        let Some(record) = exchange.records().get(edge_id) else {
            continue;
        };
        if let (Some(from), Some(to)) = (
            ref_param(record, edge_entity, from_idx),
            ref_param(record, edge_entity, to_idx),
        ) {
            adjacency.entry(from).or_default().push(to);
            nodes.insert(from);
            nodes.insert(to);
        }
    }
    for neighbors in adjacency.values_mut() {
        neighbors.sort_unstable();
        neighbors.dedup();
    }

    let budget = out.budget();
    let mut state: BTreeMap<u64, u8> = BTreeMap::new(); // 1 = active, 2 = done
    let mut visits = 0usize;
    let mut cycles = Vec::new();
    let mut truncated = false;

    for start in nodes {
        if state.contains_key(&start) {
            continue;
        }
        let mut stack: Vec<(u64, usize, usize)> = vec![(start, 0, 0)];
        state.insert(start, 1);
        while let Some((node, next_idx, depth)) = stack.pop() {
            if visits >= budget.max_visits || depth > budget.max_depth {
                truncated = true;
                break;
            }
            visits = match visits.checked_add(1) {
                Some(next) => next,
                None => {
                    truncated = true;
                    break;
                }
            };
            let neighbors = adjacency.get(&node).map_or(&[][..], Vec::as_slice);
            if next_idx < neighbors.len() {
                let target = neighbors[next_idx];
                if let Some(next_sibling) = next_idx.checked_add(1) {
                    stack.push((node, next_sibling, depth));
                }
                match state.get(&target).copied() {
                    Some(1) => {
                        cycles.push((node, target));
                    }
                    Some(2) => {}
                    _ => {
                        state.insert(target, 1);
                        if let Some(next_depth) = depth.checked_add(1) {
                            stack.push((target, 0, next_depth));
                        }
                    }
                }
            } else {
                state.insert(node, 2);
            }
        }
        if truncated {
            break;
        }
    }

    if !cycles.is_empty() {
        for (from, to) in cycles {
            out.emit(
                rule,
                format!("{edge_entity}/#{from}->#{to}"),
                RuleOutcome::Fail,
                format!("cycle detected at back edge #{from} -> #{to}; traversal halted safely"),
            );
        }
    } else if truncated {
        out.emit(
            rule,
            edge_entity,
            RuleOutcome::Unevaluated,
            "traversal budget exhausted before completing acyclicity proof",
        );
    } else {
        out.emit(
            rule,
            edge_entity,
            RuleOutcome::Pass,
            "feature graph is acyclic within bounded traversal budget",
        );
    }
}

/// 7. Styled element appearance & coloured tessellation exception.
///
/// Detects missing appearance on `STYLED_ITEM` while checking the coloured
/// tessellation exception separately.
pub(super) fn check_styled_element_appearance(exchange: &Exchange, out: &mut FindingEmitter<'_>) {
    let styled_ids = sorted_entity_ids(exchange, "STYLED_ITEM");
    let indexed_colour_maps = sorted_entity_ids(exchange, "INDEXED_COLOUR_MAP");
    let colour_rgb_lists = sorted_entity_ids(exchange, "COLOUR_RGB_LIST");
    let has_tessellated_colour = !indexed_colour_maps.is_empty() || !colour_rgb_lists.is_empty();

    if styled_ids.is_empty() && !has_tessellated_colour {
        out.emit(
            "app_styled_element_appearance",
            "STYLED_ITEM",
            RuleOutcome::EmptyPopulation,
            "no STYLED_ITEM or indexed tessellation colour records in exchange",
        );
        return;
    }

    for styled_id in styled_ids {
        let Some(record) = exchange.records().get(styled_id) else {
            continue;
        };
        let styles = param(record, "STYLED_ITEM", 1)
            .and_then(ValueExt::list)
            .map(|items| {
                items
                    .iter()
                    .filter_map(ValueExt::reference)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if styles.is_empty() {
            out.emit(
                "app_styled_element_appearance",
                path_of("STYLED_ITEM", styled_id),
                RuleOutcome::Fail,
                "STYLED_ITEM has no appearance style assignments",
            );
        } else {
            let resolved = styles
                .iter()
                .all(|style_id| exchange.records().contains_key(*style_id));
            out.emit(
                "app_styled_element_appearance",
                path_of("STYLED_ITEM", styled_id),
                if resolved {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if resolved {
                    format!(
                        "STYLED_ITEM carries {} resolved appearance assignment(s)",
                        styles.len()
                    )
                } else {
                    "STYLED_ITEM references a missing appearance style assignment".to_owned()
                },
            );
        }
    }

    if has_tessellated_colour {
        out.emit(
            "app_coloured_tessellation_exception",
            "INDEXED_COLOUR_MAP|COLOUR_RGB_LIST",
            RuleOutcome::Pass,
            format!(
                "coloured tessellation exception active ({} colour map(s), {} rgb list(s))",
                indexed_colour_maps.len(),
                colour_rgb_lists.len()
            ),
        );
    }
}

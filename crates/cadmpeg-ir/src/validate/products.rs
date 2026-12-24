// SPDX-License-Identifier: Apache-2.0
//! Product graph and placement validation.

use crate::index::identities::BorrowedIdentities;
use cadmpeg_core::graph::keyed_cycles;

use std::collections::{BTreeMap, BTreeSet};

use super::{record_finding, record_related_finding};

pub(in crate::validate) mod decode_set;
pub(in crate::validate) mod definitions;
use crate::document::CadIr;
use crate::report::check::{Check, Finding};
use crate::report::Severity;

#[cfg(test)]
pub(super) fn check_products(ir: &CadIr, findings: &mut Vec<Finding>) {
    let records = crate::validate::design::records::DesignRecords::new(ir);
    check_products_with(ir, &records, findings);
}

pub(super) fn check_products_with(
    ir: &CadIr,
    records: &crate::validate::design::records::DesignRecords<'_>,
    findings: &mut Vec<Finding>,
) {
    let definitions = BorrowedIdentities::build(|add| {
        for definition in &ir.model.product_definitions {
            add(definition.id.as_str(), ());
        }
    });
    decode_set::check_component_records(records, findings);
    let occurrences = BorrowedIdentities::build(|add| {
        for occurrence in &ir.model.occurrences {
            add(occurrence.id.as_str(), ());
        }
    });
    let bodies = BorrowedIdentities::build(|add| {
        for body in &ir.geometry.bodies {
            add(body.id.as_str(), ());
        }
    });
    for definition in &ir.model.product_definitions {
        for body in &definition.bodies {
            if !bodies.contains(body.as_str()) {
                record_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    crate::report::Severity::Error,
                    Some(definition.id.as_str()),
                    crate::rule!(
                        "products.invalid-product-body-reference",
                        "invalid product body reference"
                    ),
                );
                break;
            }
        }
    }
    let mut owners: BorrowedIdentities<'_, &str> = BorrowedIdentities::new();
    for definition in &ir.model.product_definitions {
        for occurrence in &definition.occurrences {
            let message = if !occurrences.contains(occurrence.as_str()) {
                Some("invalid product occurrence reference")
            } else if owners.get(occurrence.as_str()).is_some() {
                Some("occurrence has more than one owning definition")
            } else {
                owners.insert_unique(occurrence.as_str(), definition.id.as_str());
                None
            };
            if let Some(message) = message {
                record_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    crate::report::Severity::Error,
                    Some(definition.id.as_str()),
                    crate::rule!("products.occurrence-owning-definition", "{message}"),
                );
                break;
            }
        }
    }
    for occurrence in &ir.model.occurrences {
        let message = if !definitions.contains(occurrence.prototype.as_str()) {
            Some("invalid occurrence prototype")
        } else if owners.get(occurrence.id.as_str()).is_none() {
            Some("occurrence has no owning definition")
        } else {
            None
        };
        if let Some(message) = message {
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                crate::report::Severity::Error,
                Some(occurrence.id.as_str()),
                crate::rule!("products.occurrence-prototype-and-owner", "{message}"),
            );
        }
    }
    check_root_definition(ir, findings);
    check_body_owners(ir, findings);
    check_placement(ir, findings);
    definitions::check(records, findings);
}

/// Part 10: where `model` is in scope and the document is not a fragment, a
/// document that holds a model record holds exactly one definition that is
/// `File` with `source: None`, the root definition, and no occurrence places
/// it (§8.1). A fragment's root can lie outside it. The counts are not in the
/// decoder admission sets, which judge candidate parts of a document.
fn check_root_definition(ir: &CadIr, findings: &mut Vec<Finding>) {
    let roots = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
        .collect::<Vec<_>>();
    match roots.split_first() {
        None if !ir.fragment
            && ir.scope().holds(cadmpeg_core::decode::ArenaClass::Model)
            && ir
                .populated_arena(cadmpeg_core::decode::ArenaClass::Model)
                .is_some() =>
        {
            record_finding(
                findings,
                Check::Counts,
                crate::report::Severity::Error,
                None,
                crate::rule!(
                    "products.document-states-no-root-definition",
                    "document states no root definition"
                ),
            );
        }
        None => {}
        Some((first, extras)) => {
            for extra in extras {
                super::record_related_finding(
                    findings,
                    Check::Counts,
                    crate::report::Severity::Error,
                    extra.id.as_str(),
                    &[first.id.as_str()],
                    crate::rule!(
                        "products.document-states-more-one-root-definition",
                        "document states more than one root definition"
                    ),
                );
            }
        }
    }
    for occurrence in &ir.model.occurrences {
        if let Some(root) = roots.iter().find(|root| root.id == occurrence.prototype) {
            super::record_related_finding(
                findings,
                Check::ReferentialIntegrity,
                crate::report::Severity::Error,
                root.id.as_str(),
                &[occurrence.id.as_str()],
                crate::rule!(
                    "products.occurrence-places-root-definition",
                    "an occurrence places the root definition"
                ),
            );
        }
    }
}

/// Part 10: every body of `CadIr.geometry` is listed by exactly one
/// definition's `bodies` and by no `instance_bodies` entry, or by
/// `instance_bodies` entries and by no definition's `bodies` (§8.1). The rule
/// holds where the root rule holds, since a body the file holds outside every
/// other definition is the root definition's.
fn check_body_owners(ir: &CadIr, findings: &mut Vec<Finding>) {
    if ir.fragment
        || !ir.scope().holds(cadmpeg_core::decode::ArenaClass::Model)
        || ir
            .populated_arena(cadmpeg_core::decode::ArenaClass::Model)
            .is_none()
    {
        return;
    }
    let marked = ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.unstated.is_some());
    let mut listing: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut instanced: BTreeSet<&str> = BTreeSet::new();
    for definition in &ir.model.product_definitions {
        for body in &definition.bodies {
            listing
                .entry(body.as_str())
                .or_default()
                .insert(definition.id.as_str());
        }
        for entry in &definition.instance_bodies {
            instanced.extend(entry.bodies.iter().map(crate::ids::BodyId::as_str));
        }
    }
    for body in &ir.geometry.bodies {
        let id = body.id.as_str();
        let owners: Vec<&str> = listing
            .get(id)
            .map(|owners| owners.iter().copied().collect())
            .unwrap_or_default();
        if owners.len() > 1 {
            record_related_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                id,
                &owners,
                crate::rule!(
                    "products.body-listed-several-definitions",
                    "body is listed by {} definitions' `bodies`; one lists it",
                    owners.len()
                ),
            );
        } else if owners.len() == 1 && instanced.contains(id) {
            let owner = owners[0];
            record_related_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                id,
                &[owner],
                crate::rule!(
                    "products.body-listed-definition-and-instance-bodies",
                    "body is listed by definition {owner}'s `bodies` and by an `instance_bodies` entry; a body an entry shows is listed by no definition's `bodies`"
                ),
            );
        } else if !marked && owners.is_empty() && !instanced.contains(id) {
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(id),
                crate::rule!(
                    "products.body-listed-no-definition",
                    "body is listed by no definition's `bodies` and by no `instance_bodies` entry"
                ),
            );
        }
    }
}

/// No definition is the prototype of an occurrence that it owns, directly or
/// through other definitions.
fn check_placement(ir: &CadIr, findings: &mut Vec<Finding>) {
    let prototypes = BorrowedIdentities::build(|add| {
        for occurrence in &ir.model.occurrences {
            add(occurrence.id.as_str(), occurrence.prototype.as_str());
        }
    });
    let placements = ir.model.product_definitions.iter().map(|definition| {
        let placed = definition.occurrences.iter();
        let placed = placed.filter_map(|occurrence| prototypes.get(occurrence.as_str()).copied());
        (definition.id.as_str(), placed)
    });
    for cycle in keyed_cycles(placements).sets {
        record_related_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            cycle[0],
            &cycle[1..],
            crate::rule!(
                "products.product-definition-places-itself",
                "product definition is the prototype of an occurrence it owns, directly or transitively"
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    mod admission;
    mod body_owners;
    mod root;

    use crate::document::CadIr;
    use crate::report::Severity;

    /// The severity and entity of each finding whose message holds `fragment`.
    pub(super) fn found(ir: &CadIr, fragment: &str) -> Vec<(Severity, Option<String>)> {
        crate::validate::validate_neutral(ir)
            .unwrap()
            .findings
            .into_iter()
            .filter(|finding| finding.message.contains(fragment))
            .map(|finding| (finding.severity, finding.entity))
            .collect()
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Part 10, Products (§8.1): what an `External` definition holds, the
//! instance-body paths and the placements an occurrence takes.

use crate::report::check::Ruled;

use crate::design::feature::{FeatureOperation, StoredOrigin};
use crate::design::selection::{OccurrencePath, StepRef};
use crate::design::units::{Quantity, UnitSystem};
use crate::document::CadIr;
use crate::products::Storage;
use crate::report::check::{Check, Finding};
use crate::report::Severity;
use crate::transform::Transform;
use crate::validate::design::records::DesignRecords;
use crate::validate::design::selections::{check_path, check_unconfigured};
use crate::validate::record_finding;

pub(super) fn check(records: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let ir = records.ir;
    let moved = records.moved_occurrences();
    for definition in &ir.model.product_definitions {
        let id = definition.id.as_str();
        if matches!(definition.storage, Storage::External(_))
            && (!definition.bodies.is_empty()
                || !definition.occurrences.is_empty()
                || records.scopes.contains_key(id))
        {
            error(
                findings,
                Check::ReferentialIntegrity,
                id,
                crate::rule!(
                    "products.external-definition-holds-bodies-occurrences-scope",
                    "an External definition holds bodies, occurrences, or a scope"
                ),
            );
        }
        for entry in &definition.instance_bodies {
            check_path(records, Some(id), &entry.occurrence, moved, id, findings);
            check_unconfigured(&entry.occurrence, id, "an instance-body path", findings);
        }
        if let Some(units) = &definition.units {
            check_units(id, units, findings);
        }
    }
    for occurrence in &ir.model.occurrences {
        let id = occurrence.id.as_str();
        for nested in &occurrence.overrides {
            check_path(
                records,
                Some(occurrence.prototype.as_str()),
                &nested.path,
                moved,
                id,
                findings,
            );
            check_unconfigured(&nested.path, id, "a nested override's path", findings);
        }
    }
    check_placements(ir, records, findings);
}

/// Each unit of a definition's authoring unit system is a `UnitSymbol` of
/// its quantity: a unit named outside an expression is one of the matching
/// quantity (§5.12).
fn check_units(id: &str, units: &UnitSystem, findings: &mut Vec<Finding>) {
    let mass = Quantity::of(0, 1, 0, 0);
    let time = Quantity::of(0, 0, 0, 1);
    let named = [
        ("length", Some(units.length), Quantity::LENGTH),
        ("angle", Some(units.angle), Quantity::ANGLE),
        ("mass", units.mass, mass),
        ("time", units.time, time),
    ];
    for (what, unit, quantity) in named {
        let Some(unit) = unit else { continue };
        if unit.canonical().1 != quantity {
            error(
                findings,
                Check::ParameterDomain,
                id,
                crate::rule!(
                    "products.definition-unit-system-not-quantity",
                    "the definition's {what} unit `{}` is no {what} unit",
                    unit.name()
                ),
            );
        }
    }
}

fn error(findings: &mut Vec<Finding>, check: Check, entity: &str, message: Ruled<'_>) {
    record_finding(findings, check, Severity::Error, Some(entity), message);
}

/// The prototype of a path's last occurrence, where the path ends in an
/// occurrence of the document.
pub(in crate::validate) fn last_prototype<'a>(
    records: &DesignRecords<'a>,
    path: &OccurrencePath,
) -> Option<&'a str> {
    match &path.0.last()?.occurrence {
        StepRef::Occurrence(occurrence) => records.prototype(occurrence.as_str()),
        StepRef::Native(_) => None,
    }
}

/// Every placement of an occurrence and every `Link.transform` has a
/// nonsingular linear part (Warning: a source may store one).
fn check_placements(ir: &CadIr, records: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut placement = |holder: &str, transform: &Transform| {
        if transform.orientation().is_none() {
            record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Warning,
                Some(holder),
                crate::rule!(
                    "products.placement-linear-part-singular",
                    "a placement's linear part is singular"
                ),
            );
        }
    };
    for occurrence in &ir.model.occurrences {
        let id = occurrence.id.as_str();
        occurrence
            .transform
            .iter()
            .chain(
                occurrence
                    .overrides
                    .iter()
                    .flat_map(|nested| &nested.transform),
            )
            .for_each(|transform| placement(id, transform));
    }
    let design = &ir.design;
    let overrides = design
        .configurations
        .iter()
        .map(|configuration| (configuration.id.as_str(), &configuration.overrides))
        .chain(
            design
                .arrangements
                .iter()
                .map(|arrangement| (arrangement.id.as_str(), &arrangement.overrides)),
        );
    for (holder, overrides) in overrides {
        for value in overrides.occurrences.values() {
            value
                .transform
                .iter()
                .chain(value.nested.iter().flat_map(|nested| &nested.transform))
                .for_each(|transform| placement(holder, transform));
        }
    }
    for scope in &design.scopes {
        for current in &scope.current {
            for transform in current.poses.values() {
                placement(scope.definition.as_str(), transform);
            }
        }
    }
    for evaluation in &design.evaluations {
        if let Some(content) = &evaluation.content {
            for transform in content.delta.poses.values().flatten() {
                placement(evaluation.id.as_str(), transform);
            }
        }
    }
    for (holder, _, definition) in records.feature_definitions() {
        if let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } = &definition.operation
        {
            if let Some(transform) = &link.transform {
                placement(holder, transform);
            }
        }
    }
}

#[cfg(test)]
mod tests;

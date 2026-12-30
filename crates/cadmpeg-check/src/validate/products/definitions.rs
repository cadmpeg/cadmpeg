// SPDX-License-Identifier: Apache-2.0
//! Part 10, Products (§8.1): what an `External` definition holds, the
//! representations occurrences and representations name, instance-body
//! paths, generated members, and the placements an occurrence takes.

use cadmpeg_ir::report::check::Ruled;
use std::collections::BTreeSet;

use cadmpeg_core::graph::keyed_cycles;

use crate::validate::design::configurations::check_configuration_ref;
use crate::validate::design::selections::{check_path, check_unconfigured};
use crate::validate::{record_finding, record_related_finding};
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::nested_override::RepresentationRef;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::design::units::{Quantity, UnitSystem};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::products::{
    GeneratedFrom, ListedContent, MemberAction, MemberRule, ProductDefinition,
    RepresentationContent, Storage,
};
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::queries::listed::ListedBodies;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::transform::Transform;

pub(super) fn check(
    ids: &ModelIndex<'_>,
    records: &DesignRecords<'_>,
    findings: &mut Vec<Finding>,
) {
    let ir = records.ir;
    let moved = records.moved_occurrences();
    let stored = ir.stored_listed_bodies();
    let eval_bodies: BTreeSet<&str> = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .flat_map(|content| content.delta.records.bodies.iter())
        .map(|body| body.id.as_str())
        .collect();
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
                cadmpeg_ir::rule!(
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
        check_representations(
            ids,
            records,
            moved,
            &stored,
            &eval_bodies,
            definition,
            findings,
        );
        if let Some(shown) = &definition.default_representation {
            check_representation(records, Some(id), shown, id, findings);
        }
        if let Some(generated) = &definition.generated_from {
            check_generated_from(records, definition, generated, findings);
        }
    }
    for occurrence in &ir.model.occurrences {
        let id = occurrence.id.as_str();
        if let Some(shown) = &occurrence.representation {
            check_representation(
                records,
                Some(occurrence.prototype.as_str()),
                shown,
                id,
                findings,
            );
        }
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
            if let Some(shown) = &nested.representation {
                check_representation(
                    records,
                    settled_prototype(records, &nested.path),
                    shown,
                    id,
                    findings,
                );
            }
        }
    }
    check_generation(ir, findings);
    check_placements(ir, findings);
}

/// Each unit of a definition's authoring unit system is a `UnitSymbol` of
/// its quantity: a unit named outside an expression is one of the matching
/// quantity (§5.12).
fn check_units(id: &str, units: &UnitSystem, findings: &mut Vec<Finding>) {
    let mass = Quantity::of(0, 1, 0, 0);
    let time = Quantity::of(0, 0, 0, 1);
    let named = [
        ("length", Some(units.length), Quantity::LENGTH),
        ("angle", units.angle, Quantity::ANGLE),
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
                cadmpeg_ir::rule!(
                    "products.definition-unit-system-not-quantity",
                    "the definition's {what} unit `{}` is no {what} unit",
                    unit.name()
                ),
            );
        }
    }
}

fn error(findings: &mut Vec<Finding>, check: Check, entity: &str, message: Ruled<'_>) {
    crate::validate::record_error(findings, check, entity, message);
}

pub(in crate::validate) fn last_prototype<'a>(
    records: &DesignRecords<'a>,
    path: &OccurrencePath,
) -> Option<&'a str> {
    records.prototype(path.last_occurrence_id()?.as_str())
}

pub(in crate::validate) fn settled_prototype<'a>(
    records: &DesignRecords<'a>,
    path: &OccurrencePath,
) -> Option<&'a str> {
    let occurrence = path.last_occurrence_id()?.as_str();
    (!records.prototype_is_replaced(occurrence))
        .then(|| records.prototype(occurrence))
        .flatten()
}

pub(in crate::validate) fn check_representation(
    records: &DesignRecords<'_>,
    prototype: Option<&str>,
    shown: &RepresentationRef,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    if let RepresentationRef::Named(name) = shown {
        check_representation_name(records, prototype, name.as_str(), at, findings);
    }
}

fn check_representation_name(
    records: &DesignRecords<'_>,
    prototype: Option<&str>,
    name: &str,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    let Some(definition) = prototype.and_then(|prototype| records.definitions.get(prototype))
    else {
        return;
    };
    let Some(representations) = &definition.representations else {
        return;
    };
    let named = representations
        .iter()
        .any(|representation| representation.name.as_str() == name);
    if !named && definition.unstated.is_none() {
        error(
            findings,
            Check::ReferentialIntegrity,
            at,
            cadmpeg_ir::rule!(
                "products.representation-no-representation",
                "representation `{name}` is no representation of {}",
                definition.id.as_str()
            ),
        );
    }
}

fn check_representations(
    ids: &ModelIndex<'_>,
    records: &DesignRecords<'_>,
    moved: &BTreeSet<&str>,
    stored: &ListedBodies,
    eval_bodies: &BTreeSet<&str>,
    definition: &ProductDefinition,
    findings: &mut Vec<Finding>,
) {
    let id = definition.id.as_str();
    let mut names = BTreeSet::new();
    for representation in definition.representations.iter().flatten() {
        let name = representation.name.as_str();
        if !names.insert(name) {
            error(
                findings,
                Check::Counts,
                id,
                cadmpeg_ir::rule!(
                    "products.representations-definition-name",
                    "two representations of the definition are named `{name}`"
                ),
            );
        }
        match &representation.content {
            Some(RepresentationContent::Listed(listed)) => {
                check_listed(
                    ids,
                    records,
                    moved,
                    stored,
                    eval_bodies,
                    definition,
                    name,
                    listed,
                    findings,
                );
            }
            Some(RepresentationContent::Members(rule)) => {
                check_member_rule(records, moved, id, name, rule, findings);
            }
            Some(RepresentationContent::Document(_)) | None => {}
        }
    }
}

/// The bodies, features, and occurrences a representation lists are the
/// definition's. With `design` out of scope the scope rule reports the
/// features (§2.1).
#[allow(clippy::too_many_arguments)]
fn check_listed(
    ids: &ModelIndex<'_>,
    records: &DesignRecords<'_>,
    moved: &BTreeSet<&str>,
    stored: &ListedBodies,
    eval_bodies: &BTreeSet<&str>,
    definition: &ProductDefinition,
    name: &str,
    listed: &ListedContent,
    findings: &mut Vec<Finding>,
) {
    let id = definition.id.as_str();
    let bodies = definition
        .bodies
        .iter()
        .filter(|_| !listed.bodies.is_empty())
        .collect::<BTreeSet<_>>();
    for body in &listed.bodies {
        let exists = ids.bodies(body.as_str(), StandardIndex).is_some()
            || eval_bodies.contains(body.as_str());
        if exists
            && !bodies.contains(body)
            && !stored.contains(&(definition.id.clone(), body.clone()))
        {
            crate::validate::record_missing(
                findings,
                Check::ReferentialIntegrity,
                id,
                body.as_str(),
                cadmpeg_ir::rule!(
                    "products.representation-names-no-body-definition",
                    "representation `{name}` names {}, which is no body of the definition",
                    body.as_str()
                ),
            );
        }
    }
    let occurrences = definition
        .occurrences
        .iter()
        .filter(|_| !listed.occurrences.is_empty())
        .collect::<BTreeSet<_>>();
    for occurrence in &listed.occurrences {
        if records.occurrences.contains_key(occurrence.as_str())
            && !occurrences.contains(occurrence)
            && !moved.contains(occurrence.as_str())
        {
            crate::validate::record_missing(
                findings,
                Check::ReferentialIntegrity,
                id,
                occurrence.as_str(),
                cadmpeg_ir::rule!(
                    "products.representation-names-no-occurrence-definition",
                    "representation `{name}` names {}, which is no occurrence of the definition",
                    occurrence.as_str()
                ),
            );
        }
    }
    if !records
        .ir
        .scope()
        .holds(cadmpeg_core::decode::ArenaClass::Design)
    {
        return;
    }
    for feature in &listed.features {
        let feature = feature.as_str();
        let exists = records.features.contains_key(feature);
        let scope = records.scope_of(MemberKey::Feature(feature));
        let in_scope = match scope {
            Some(scope) => scope == id || records.spanned_definitions(scope).contains(id),
            None => records.members_unstated(),
        };
        if !exists || !in_scope {
            crate::validate::record_missing(
                findings,
                Check::ReferentialIntegrity,
                id,
                feature, cadmpeg_ir::rule!(
                    "products.representation-names-no-feature-definition-scope",
                    "representation `{name}` names {feature}, which is no feature of the definition's scope"
                ),
            );
        }
    }
}

fn check_member_rule(
    records: &DesignRecords<'_>,
    moved: &BTreeSet<&str>,
    id: &str,
    name: &str,
    rule: &MemberRule,
    findings: &mut Vec<Finding>,
) {
    if matches!(
        rule.unlisted,
        Some(MemberAction::Substitute(_) | MemberAction::ReplaceBy(_))
    ) {
        error(
            findings,
            Check::ReferentialIntegrity,
            id,
            cadmpeg_ir::rule!(
                "products.representation-applies-substitution-instances-no-member",
                "representation `{name}` applies a substitution to the instances no member names"
            ),
        );
    }
    let mut paths = BTreeSet::new();
    let all_paths = rule
        .members
        .iter()
        .map(|member| &member.path)
        .collect::<BTreeSet<_>>();
    for member in &rule.members {
        check_path(records, Some(id), &member.path, moved, id, findings);
        check_unconfigured(&member.path, id, "a representation member's path", findings);
        if !paths.insert(&member.path) {
            error(
                findings,
                Check::Counts,
                id,
                cadmpeg_ir::rule!(
                    "products.representation-members-one-instance",
                    "two members of representation `{name}` name one instance"
                ),
            );
        }
        match &member.action {
            MemberAction::Substitute(substitute) => check_representation_name(
                records,
                settled_prototype(records, &member.path),
                substitute.as_str(),
                id,
                findings,
            ),
            MemberAction::ReplaceBy(replacing) => {
                if replacing.is_empty() {
                    error(
                        findings,
                        Check::ReferentialIntegrity,
                        id,
                        cadmpeg_ir::rule!(
                            "products.representation-replaces-member-no-occurrence",
                            "representation `{name}` replaces a member by no occurrence"
                        ),
                    );
                }
                for path in replacing {
                    check_path(records, Some(id), path, moved, id, findings);
                    check_unconfigured(path, id, "a replacing occurrence's path", findings);
                    check_replacement(records, id, name, path, findings);
                    if all_paths.contains(path) {
                        error(
                            findings,
                            Check::ReferentialIntegrity,
                            id,
                            cadmpeg_ir::rule!(
                                "products.representation-replaces-member-member-own-path",
                                "representation `{name}` replaces a member by a member's own path"
                            ),
                        );
                    }
                }
            }
            MemberAction::Include
            | MemberAction::Exclude
            | MemberAction::Detail(_)
            | MemberAction::Native(_) => {}
        }
    }
}

fn check_replacement(
    records: &DesignRecords<'_>,
    id: &str,
    name: &str,
    path: &OccurrencePath,
    findings: &mut Vec<Finding>,
) {
    let Some(last) = path.last_occurrence_id() else {
        return;
    };
    let placed = records.occurrences.get(last.as_str());
    if placed.is_some_and(|occurrence| occurrence.suppressed != Some(true)) {
        error(
            findings,
            Check::ReferentialIntegrity,
            id,
            cadmpeg_ir::rule!(
                "products.representation-replaces-member-unsuppressed-occurrence",
                "representation `{name}` replaces a member by {}, which is not suppressed",
                last.as_str()
            ),
        );
    }
}

fn check_generated_from(
    records: &DesignRecords<'_>,
    definition: &ProductDefinition,
    generated: &GeneratedFrom,
    findings: &mut Vec<Finding>,
) {
    let holder = definition.id.as_str();
    let factory = generated
        .definition
        .as_ref()
        .map(cadmpeg_ir::ids::ProductDefinitionId::as_str);
    match &generated.configuration {
        Some(row) => check_configuration_ref(records, row, factory, holder, findings),
        None if factory.is_none() && definition.unstated.is_none() => error(
            findings,
            Check::ReferentialIntegrity,
            holder,
            cadmpeg_ir::rule!(
                "products.definition-generated-no-factory-no-row",
                "the definition is generated from a factory and states neither it nor the row"
            ),
        ),
        None => {}
    }
}

fn check_generation(ir: &CadIr, findings: &mut Vec<Finding>) {
    let factories = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| {
            let factory = definition.generated_from.as_ref()?.definition.as_ref()?;
            Some((definition.id.as_str(), [factory.as_str()]))
        });
    for cycle in keyed_cycles(factories).sets {
        record_related_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            cycle[0],
            &cycle[1..],
            cadmpeg_ir::rule!(
                "products.definition-generated-itself",
                "the definition is generated from itself"
            ),
        );
    }
}

fn check_placements(ir: &CadIr, findings: &mut Vec<Finding>) {
    let mut placement = |holder: &str, transform: &Transform| {
        if transform.orientation().is_none() {
            record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Warning,
                Some(holder),
                cadmpeg_ir::rule!(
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
    for (holder, _, definition) in design.feature_definitions() {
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

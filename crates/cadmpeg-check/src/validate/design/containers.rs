// SPDX-License-Identifier: Apache-2.0
//! The container tree and membership (§5.2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::graph::keyed_cycles;

use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check_containers(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    check_scope_contents(index, findings);
    let design = &index.ir.design;
    let mut listings: BTreeMap<MemberKey<'_>, usize> = BTreeMap::new();
    for container in &design.containers {
        let id = container.id().as_str();
        for member in container.members() {
            let key = MemberKey::of(member);
            let slot = listings.entry(key).or_default();
            if let Some(next) = slot.checked_add(1_usize) {
                *slot = next;
            }
            if !index.member_exists(key) {
                super::missing_record(
                    findings,
                    id,
                    key.id(),
                    cadmpeg_ir::rule!(
                        "design.container-lists-no-record-design",
                        "container lists {key}, which is no record of the design"
                    ),
                );
            }
        }
        check_order(container, findings);
    }
    for scope in &design.scopes {
        for root in &scope.roots {
            let slot = listings
                .entry(MemberKey::Container(root.as_str()))
                .or_default();
            if let Some(next) = slot.checked_add(1_usize) {
                *slot = next;
            }
            if !index.containers.contains_key(root.as_str()) {
                super::missing_record(
                    findings,
                    scope.definition.as_str(),
                    root.as_str(),
                    cadmpeg_ir::rule!(
                        "design.scope-root-no-container-design",
                        "scope root {} is no container of the design",
                        root.as_str()
                    ),
                );
            }
        }
    }
    let unstated = index.members_unstated();
    let records = design
        .features
        .iter()
        .map(|feature| MemberKey::Feature(feature.id.as_str()))
        .chain(
            design
                .containers
                .iter()
                .map(|container| MemberKey::Container(container.id().as_str())),
        );
    for key in records {
        let count = listings.get(&key).copied().unwrap_or_default();
        if count > 1 || (count == 0 && !unstated) {
            super::error(
                findings,
                key.id(),
                cadmpeg_ir::rule!("design.member-scope-root-times-member-exactly", 
                    "{key} is a member or scope root {count} times; it is a member of exactly one container or a root of exactly one scope"
                ),
            );
        }
    }
    let parents = design.containers.iter().map(|container| {
        let id = container.id().as_str();
        (id, index.parents.get(&MemberKey::Container(id)).copied())
    });
    for id in keyed_cycles(parents).members() {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.container-own-ancestor-through-membership-containers",
                "container is its own ancestor through membership; containers form a tree"
            ),
        );
    }
}

/// A scope holds a root container that has a member, a parameter, program,
/// sheet-metal rule, configuration, arrangement, publication, weld, cable
/// route, motion study, motion trace, contact set, or list of configuration
/// rules that names it, an `occurrences` entry, or a setup that names it (§5.1).
fn check_scope_contents(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let ir = index.ir;
    let design = &ir.design;
    let mut named: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    named.extend(design.parameters.iter().map(|record| record.scope.as_str()));
    named.extend(design.programs.iter().map(|record| record.scope.as_str()));
    named.extend(
        design
            .sheet_metal_rules
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .configurations
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .arrangements
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .publications
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(design.welds.iter().map(|record| record.scope.as_str()));
    named.extend(
        design
            .cable_routes
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .motion_studies
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .motion_traces
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .contact_sets
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(
        design
            .configuration_rules
            .iter()
            .map(|record| record.scope.as_str()),
    );
    named.extend(ir.process.setups.iter().map(|setup| setup.scope.as_str()));
    for scope in &design.scopes {
        let definition = scope.definition.as_str();
        let filled_root = scope.roots.iter().any(|root| {
            index
                .containers
                .get(root.as_str())
                .is_some_and(|container| !container.members().is_empty())
        });
        if scope.unstated.is_none()
            && !filled_root
            && scope.occurrences.is_empty()
            && !named.contains(definition)
        {
            super::error(
                findings,
                definition,
                cadmpeg_ir::rule!("design.scope-holds-nothing", "design scope holds no member, parameter, program, rule, configuration, arrangement, publication, occurrence design, or setup"),
            );
        }
    }
}

fn check_order(container: &Container, findings: &mut Vec<Finding>) {
    let Container::Ordered {
        id,
        members,
        folders,
        rollback,
        ..
    } = container
    else {
        return;
    };
    let id = id.as_str();
    if let Some(Rollback::Before(member)) = rollback {
        if !members.contains(member) {
            super::missing_record(
                findings,
                id,
                MemberKey::of(member).id(),
                cadmpeg_ir::rule!(
                    "design.rollback-names-no-member-container",
                    "rollback names {}, which is no member of the container",
                    MemberKey::of(member)
                ),
            );
        }
    }
    let count = members.len();
    for folder in folders {
        let in_range = usize::try_from(folder.last).is_ok_and(|last| last < count);
        if folder.first > folder.last || !in_range {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.folder-no-run-container-members",
                    "folder {}..={} is no run of the container's {count} members",
                    folder.first,
                    folder.last
                ),
            );
        }
    }
    for (at, first) in folders.iter().enumerate() {
        for second in at
            .checked_add(1_usize)
            .and_then(|start| folders.get(start..))
            .into_iter()
            .flatten()
        {
            if first.crosses(second) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.folders-neither-nest-nor-disjoint",
                        "folders {}..={} and {}..={} neither nest nor are disjoint",
                        first.first,
                        first.last,
                        second.first,
                        second.last
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;

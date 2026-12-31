// SPDX-License-Identifier: Apache-2.0
//! A configuration's `materials` (§5.11): a `target` picks bodies of the
//! scope's definitions, and no two entries select one body.
//!
//! An entry selects the bodies its picks' `resolved` entities name, and, in
//! the scope's active configuration, whose current states are stored, the
//! bodies its names match there. A configuration that is not active has no
//! stored current states, so only `resolved` decides there.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::report::check::Finding;

use super::fit::possible_kinds;

use super::index::DesignIndex;
use super::matching::Matchers;
use super::ops::picks;
use super::selections::{resolving_definition, Stored};

pub(super) fn check<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    findings: &mut Vec<Finding>,
) {
    let ir = index.records.ir;
    let owners: BTreeMap<&str, &str> = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            definition
                .bodies
                .iter()
                .map(move |body| (body.as_str(), definition.id.as_str()))
        })
        .collect();
    let bodies: BTreeSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    for configuration in &ir.design.configurations {
        let at = configuration.id.as_str();
        let scope = configuration.scope.as_str();
        let stands = index.records.definitions.contains_key(scope);
        let active = index
            .records
            .scopes
            .get(scope)
            .and_then(|record| record.active_configuration.as_ref())
            == Some(&configuration.id);
        let extents = matchers.states().extents_for_scope(scope);
        let matcher = (active && !extents.is_empty())
            .then(|| matchers.get(&Stored::Extents(extents)))
            .flatten();
        let mut selected: Vec<(usize, BTreeSet<&str>)> = Vec::new();
        for (entry, material) in configuration.materials.iter().enumerate() {
            let Some(target) = &material.target else {
                continue;
            };
            let Some(picks) = picks::named(target) else {
                continue;
            };
            let mut chosen = BTreeSet::new();
            for pick in picks {
                let target_is_body = picks_bodies(pick);
                if !target_is_body {
                    super::error(
                        findings,
                        at,
                        cadmpeg_ir::rule!(
                            "design.material-target-picks-something-other-body",
                            "a material's target picks something other than a body"
                        ),
                    );
                }
                let definition = resolving_definition(index, Some(&configuration.scope), pick);
                if let Some(definition) = definition {
                    if stands && !index.records.may_span(scope, definition) {
                        super::missing_record(findings, at, definition, cadmpeg_ir::rule!("design.material-target-picks-no-definition-scope", "a material's target picks in {definition}, which is no definition the scope spans"));
                    }
                }
                match &pick.resolved {
                    Some(resolved) => {
                        for entity in resolved {
                            let EntityRef::Body(body) = entity else {
                                if target_is_body {
                                    super::error(
                                        findings,
                                        at,
                                        cadmpeg_ir::rule!(
                                            "design.material-target-resolves-no-body",
                                            "a material's target resolves to {}, which is no body",
                                            entity.id()
                                        ),
                                    );
                                }
                                continue;
                            };
                            let owner = owners.get(body.as_str());
                            if let Some(owner) = owner {
                                if stands && !index.records.may_span(scope, owner) {
                                    super::error(findings, at, cadmpeg_ir::rule!("design.material-target-resolves-body-no-definition", "a material's target resolves to {}, a body of {owner}, which is no definition the scope spans", body.as_str()));
                                }
                            }
                            chosen.insert(body.as_str());
                        }
                    }
                    None => {
                        if let (Some(matcher), PickTarget::Entity(name), None) =
                            (&matcher, &pick.target, &pick.context)
                        {
                            chosen.extend(
                                matcher
                                    .matched(name)
                                    .into_iter()
                                    .filter(|entity| bodies.contains(entity)),
                            );
                        }
                    }
                }
            }
            for (earlier, bodies) in &selected {
                if let Some(body) = bodies.intersection(&chosen).next() {
                    super::error(findings, at, cadmpeg_ir::rule!("design.materials-both-select-body-no-two", "materials {earlier} and {entry} both select body {body}; no two entries select one body"));
                }
            }
            selected.push((entry, chosen));
        }
    }
}

fn picks_bodies(pick: &Picked) -> bool {
    if matches!(
        pick.target,
        PickTarget::SketchEntity(_) | PickTarget::SpatialSketchEntity(_) | PickTarget::Datum { .. }
    ) {
        return false;
    }
    possible_kinds(None, &pick.target).is_none_or(super::fit::KindSet::contains_body)
}

#[cfg(test)]
mod tests;

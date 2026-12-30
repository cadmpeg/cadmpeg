// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal bodies of a state and the rules that govern them (§6.6),
//! read one configuration, or one arrangement over a configuration, at a
//! time, with the definition and suppression in force there: whether the
//! state entering a feature holds a sheet-metal body, the literal thickness
//! of each sheet where the features before it keep every sheet's thickness
//! edges, an `Extrude.sheet_cut` cuts a sheet-metal body, and each body has
//! at most one governing rule.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::configuration::Arrangement;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
use cadmpeg_ir::design::ops::sheet_metal::{Flange, Hem, SheetMetalKind};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Thickness};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, SetSelection};
use cadmpeg_ir::report::check::Finding;

use super::index::{DesignIndex, StateAt};
use super::ops::picks::{self, share_pick};
use cadmpeg_ir::queries::design::MemberKey;

pub(super) const fn named_rule(kind: &SheetMetalKind) -> Option<&SheetMetalRuleId> {
    match kind {
        SheetMetalKind::ApplyRule { rule, .. } => Some(rule),
        SheetMetalKind::Wall { rule, .. }
        | SheetMetalKind::ContourFlange { rule, .. }
        | SheetMetalKind::CornerSeam { rule, .. }
        | SheetMetalKind::ExtrudedHole { rule, .. }
        | SheetMetalKind::Stamp { rule, .. }
        | SheetMetalKind::ToolForm { rule, .. } => rule.as_ref(),
        SheetMetalKind::Flange(Flange { rule, .. }) | SheetMetalKind::Hem(Hem { rule, .. }) => {
            rule.as_ref()
        }
        SheetMetalKind::Convert(convert) => convert.rule.as_ref(),
        _ => None,
    }
}

pub(super) struct Entering {
    pub(super) sheet_metal: bool,
    pub(super) thicknesses: Option<Vec<f64>>,
}

enum Effect<'a> {
    Keeps,
    Reshapes,
    Deletes(&'a DeleteBodies),
    Sheet(Option<Vec<f64>>),
    Unknown,
}

/// One reading of a scope's features: a configuration, and an arrangement
/// whose overrides resolve over it (§5.1).
#[derive(Clone, Copy)]
pub(super) struct Reading<'a> {
    pub(super) configuration: Option<&'a str>,
    pub(super) arrangement: Option<&'a Arrangement>,
}

impl<'a> Reading<'a> {
    pub(super) const fn of(configuration: Option<&'a str>) -> Self {
        Self {
            configuration,
            arrangement: None,
        }
    }

    /// Whether a feature is suppressed; `None` where that is a dimension
    /// that is not literal (§10, Bounded values), or is not known.
    pub(super) fn suppressed(self, index: &DesignIndex<'a>, feature: &Feature) -> Option<bool> {
        let own = index
            .records
            .feature_overrides(&feature.id, self.configuration, self.arrangement)?
            .into_iter()
            .find_map(|stated| stated.suppressed);
        if own.is_none() && feature.suppressed.is_none() {
            return Some(false);
        }
        cadmpeg_ir::design::configuration::suppressed_in::<std::convert::Infallible>(
            feature,
            own,
            |_| Ok(None),
        )
        .ok()
        .flatten()
    }
}

pub(super) fn entering<'a>(
    index: &DesignIndex<'a>,
    feature: &'a str,
    reading: Reading<'a>,
) -> Option<Entering> {
    index.entering(feature)?;
    let owner = index.owner_definition(feature)?;
    let definition = index.records.definitions.get(owner.as_str())?;
    if !definition.occurrences.is_empty() || !definition.instance_bodies.is_empty() {
        return None;
    }
    let mut thicknesses = Some(Vec::new());
    let mut sheets = Vec::new();
    let mut reshapers = Vec::new();
    let mut deleters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for &id in index.state_features(StateAt::Entering(feature))?.iter() {
        let record = *index.records.features.get(id)?;
        let suppressed = reading.suppressed(index, record);
        if suppressed == Some(true) {
            continue;
        }
        match effect(
            index,
            &index
                .records
                .definition_in(record, reading.configuration, reading.arrangement)?
                .operation,
        ) {
            Effect::Keeps => {}
            Effect::Reshapes => {
                thicknesses = None;
                reshapers.push(id);
            }
            Effect::Deletes(delete) => {
                thicknesses = None;
                if suppressed == Some(false) {
                    for sheet in whole_results(delete) {
                        deleters.entry(sheet).or_default().push(id);
                    }
                }
            }
            Effect::Sheet(found) => {
                sheets.push(id);
                match (&mut thicknesses, found, suppressed) {
                    (Some(all), Some(found), Some(false)) => all.extend(found),
                    (all, _, _) => *all = None,
                }
            }
            Effect::Unknown => return None,
        }
    }
    let before = |earlier: &str, feature: &'a str| {
        index
            .state_features(StateAt::Entering(feature))
            .is_none_or(|state| state.contains(earlier))
    };
    let sheet_metal = sheets.iter().any(|&sheet| match deleters.get(sheet) {
        None => true,
        Some(deletes) => reshapers.iter().any(|&reshaper| {
            before(sheet, reshaper) && deletes.iter().all(|&delete| before(reshaper, delete))
        }),
    });
    Some(Entering {
        sheet_metal,
        thicknesses,
    })
}

fn whole_results(delete: &DeleteBodies) -> Vec<&str> {
    let Some(picks) = picks::named(&delete.bodies) else {
        return Vec::new();
    };
    if delete.retain != Some(Retention::DeleteSelected) {
        return Vec::new();
    }
    picks
        .iter()
        .filter_map(|pick| match (&pick.context, &pick.target) {
            (None, PickTarget::FeatureResult(feature)) if pick.resolved.is_none() => {
                Some(feature.as_str())
            }
            _ => None,
        })
        .collect()
}

pub(super) fn readings<'a>(index: &DesignIndex<'a>, member: MemberKey<'a>) -> Vec<Reading<'a>> {
    let records = &index.records;
    let scope = records.scope_of(member);
    let configurations: Vec<Option<&'a str>> = std::iter::once(None)
        .chain(
            scope
                .and_then(|scope| records.scope_configurations.get(scope))
                .into_iter()
                .flatten()
                .map(|configuration| Some(configuration.id.as_str())),
        )
        .collect();
    let mut readings: Vec<Reading<'a>> = configurations.iter().copied().map(Reading::of).collect();
    let arrangements = records
        .arrangements
        .values()
        .copied()
        .filter(|arrangement| {
            Some(arrangement.scope.as_str()) == scope
                && arrangement
                    .overrides
                    .features
                    .values()
                    .any(|stated| stated.definition.is_some() || stated.suppressed.is_some())
        });
    for arrangement in arrangements {
        let applies: Vec<Option<&'a str>> = match &arrangement.configuration {
            Some(configuration) => vec![Some(configuration.as_str())],
            None => configurations.clone(),
        };
        readings.extend(applies.into_iter().map(|configuration| Reading {
            configuration,
            arrangement: Some(arrangement),
        }));
    }
    readings
}

fn effect<'a>(index: &DesignIndex<'_>, operation: &'a FeatureOperation) -> Effect<'a> {
    if operation.cannot_change_state() {
        return Effect::Keeps;
    }
    match operation {
        FeatureOperation::Curve(_) | FeatureOperation::ReverseBodies(_) => Effect::Keeps,
        FeatureOperation::DeleteBodies(delete) => Effect::Deletes(delete),
        FeatureOperation::Extrude(_)
        | FeatureOperation::Revolve(_)
        | FeatureOperation::Sweep(_)
        | FeatureOperation::HelicalSweep(_)
        | FeatureOperation::Rib(_)
        | FeatureOperation::Primitive(_)
        | FeatureOperation::Loft(_)
        | FeatureOperation::Fillet(_)
        | FeatureOperation::Chamfer(_)
        | FeatureOperation::Hole(_)
        | FeatureOperation::Thread(_)
        | FeatureOperation::Emboss(_)
        | FeatureOperation::Dome(_)
        | FeatureOperation::Pattern(_)
        | FeatureOperation::Combine(_)
        | FeatureOperation::Split(_)
        | FeatureOperation::Extract(_)
        | FeatureOperation::TransformBodies(_)
        | FeatureOperation::MaterialRemoval => Effect::Reshapes,
        FeatureOperation::SheetMetal(sheet) => Effect::Sheet(thicknesses(index, &sheet.kind)),
        _ => Effect::Unknown,
    }
}

fn thicknesses(index: &DesignIndex<'_>, kind: &SheetMetalKind) -> Option<Vec<f64>> {
    let rule = named_rule(kind);
    let mut found = Vec::new();
    if let Some(rule) = rule {
        let record = index
            .records
            .ir
            .design
            .sheet_metal_rules
            .iter()
            .find(|record| record.id == *rule)?;
        found.push(record.thickness.as_ref()?.literal()?.get());
    }
    match kind {
        SheetMetalKind::Wall { thickness, .. } => match thickness {
            Some(thickness) => found.push(thickness.literal()?.get()),
            None => {
                rule?;
            }
        },
        SheetMetalKind::ContourFlange { thickness, .. } => match thickness {
            Some(thickness) => found.push(whole(thickness)?),
            None => {
                rule?;
            }
        },
        SheetMetalKind::Convert(convert) => {
            found.push(convert.thickness.as_ref()?.literal()?.get());
        }
        SheetMetalKind::Stamp { .. }
        | SheetMetalKind::ToolForm { .. }
        | SheetMetalKind::Connect { .. }
        | SheetMetalKind::Native(_) => return None,
        _ => {}
    }
    Some(found)
}

fn whole(thickness: &Thickness) -> Option<f64> {
    match thickness {
        Thickness::OneSide { value, .. } => Some(value.as_ref()?.literal()?.get()),
        Thickness::Symmetric(value) => Some(value.literal()?.get()),
        Thickness::Offsets { outside, inside } => {
            let total = outside.as_ref()?.literal()?.get() + inside.as_ref()?.literal()?.get();
            (total > 0.0).then_some(total)
        }
        Thickness::Native(_) => None,
    }
}

fn sheet_cut(definition: &FeatureDefinition) -> bool {
    matches!(
        &definition.operation,
        FeatureOperation::Extrude(extrude)
            if extrude.sheet_cut.is_some()
                && matches!(
                    extrude.output.boolean,
                    Some(Boolean::Apply { op: BooleanOp::Cut, .. })
                )
    )
}

/// An `Extrude.sheet_cut` cuts a sheet-metal body, and each sheet-metal body
/// has at most one governing rule (§6.6), in each reading where the features
/// are in force.
pub(super) fn check(index: &DesignIndex<'_>, findings: &mut Vec<Finding>) {
    for feature in &index.records.ir.design.features {
        let id = feature.id.as_str();
        let uncut = readings(index, MemberKey::Feature(id))
            .into_iter()
            .any(|reading| {
                reading.suppressed(index, feature) == Some(false)
                    && index
                        .records
                        .definition_in(feature, reading.configuration, reading.arrangement)
                        .is_some_and(sheet_cut)
                    && entering(index, id, reading).is_some_and(|state| !state.sheet_metal)
            });
        if uncut {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.sheet-cut-no-sheet-metal-body",
                    "Extrude.sheet_cut occurs in an extrude whose entering state holds no sheet-metal body"
                ),
            );
        }
    }
    for (&id, &container) in &index.records.containers {
        if let Container::Unordered { members, .. } = container {
            check_applied_rules(index, id, members, findings);
        }
    }
}

fn check_applied_rules<'a>(
    index: &DesignIndex<'a>,
    container: &'a str,
    members: &'a BTreeSet<Member>,
    findings: &mut Vec<Finding>,
) {
    let features: Vec<&'a Feature> = members
        .iter()
        .filter_map(|member| match member {
            Member::Feature(id) => index.records.features.get(id.as_str()).copied(),
            Member::Container(_) => None,
        })
        .collect();
    let mut governed = BTreeSet::new();
    for reading in readings(index, MemberKey::Container(container)) {
        let mut applied: Vec<(&str, &SheetMetalRuleId, &SetSelection)> = Vec::new();
        for &feature in &features {
            if reading.suppressed(index, feature) != Some(false) {
                continue;
            }
            if let Some(FeatureOperation::SheetMetal(sheet)) = index
                .records
                .definition_in(feature, reading.configuration, reading.arrangement)
                .map(|definition| &definition.operation)
            {
                if let SheetMetalKind::ApplyRule {
                    rule,
                    bodies: Some(bodies),
                } = &sheet.kind
                {
                    applied.push((feature.id.as_str(), rule, bodies));
                }
            }
        }
        for (at, (first, rule, bodies)) in applied.iter().enumerate() {
            let Some(rest) = at
                .checked_add(1_usize)
                .and_then(|start| applied.get(start..))
            else {
                continue;
            };
            for (second, other, picked) in rest {
                if rule != other && bodies.at == picked.at && share_pick(bodies, picked) {
                    governed.insert((*first, *second, rule.as_str(), other.as_str()));
                }
            }
        }
    }
    for (first, second, rule, other) in governed {
        super::error(
            findings,
            second,
            cadmpeg_ir::rule!(
                "design.apply-rules-govern-one-body",
                "ApplyRule features {first} and {second} of one unordered container make rules {rule} and {other} govern one body"
            ),
        );
    }
}

#[cfg(test)]
mod tests;

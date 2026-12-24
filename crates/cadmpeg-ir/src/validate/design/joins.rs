// SPDX-License-Identifier: Apache-2.0
//! An `Apply` with `Join` occurs only where the feature's input state, where
//! it is stored, holds a body the feature can join: a first solid feature is
//! `NewBody` (§6).
//!
//! A feature that builds a solid joins a solid body, or an unmarked body
//! without regions, which an earlier feature emptied; any other feature joins
//! a body of any kind. The input state is the state entering the feature, in
//! each stored form it has: the current state at that position, or each
//! stored evaluation of it, read through its chain of bases.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::feature::{boolean_field, BooleanField, FeatureOperation};
use crate::design::options::{BodyForm, Boolean, BooleanOp, SolidOutput};
use crate::design::selection::Anchor;
use crate::report::check::Finding;
use crate::topology::{Body, BodyKind};

use super::index::DesignIndex;
use super::selections::{anchored_states, Site, Stored};
use super::states::{Extent, States};
use super::Holder;

static INPUT: Anchor = Anchor::Input;

/// Checks every feature whose definition, in the configuration of a stored
/// input state, joins.
pub(super) fn check<'a>(index: &DesignIndex<'a>, states: &States<'a>, findings: &mut Vec<Finding>) {
    let records = &index.records;
    let ir = records.ir;
    let arena: BTreeMap<&str, &Body> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| (body.id.as_str(), body))
        .collect();
    let mut regions_of = BTreeMap::<&str, Vec<&str>>::new();
    for region in &ir.geometry.regions {
        regions_of
            .entry(region.body.as_str())
            .or_default()
            .push(region.id.as_str());
    }
    for feature in &ir.design.features {
        let id = feature.id.as_str();
        let site = Site {
            holder: Holder::Definition(feature),
            anchor: &INPUT,
            owner: index.owner_definition(id),
        };
        let mut messages = BTreeSet::new();
        for state in anchored_states(index, states, site) {
            let configuration = state.configuration(records);
            let Some(definition) = records.definition_in(feature, configuration, None) else {
                continue;
            };
            let operation = &definition.operation;
            let joins = matches!(
                boolean_field(operation),
                BooleanField::Stated(Boolean::Apply {
                    op: BooleanOp::Join,
                    ..
                })
            );
            if !joins {
                continue;
            }
            let Some(bodies) = input_bodies(states, &state, &arena) else {
                continue;
            };
            let solid = builds_solid(operation);
            let joinable = if solid {
                bodies
                    .values()
                    .any(|body| matches!(body.kind, BodyKind::Solid | BodyKind::General))
                    || holds_emptied_body(states, &state, &bodies, &regions_of)
            } else {
                !bodies.is_empty()
            };
            if !joinable {
                messages.insert(if solid {
                    "an Apply with Join builds a solid whose stored input state holds no solid body; a first solid feature is NewBody"
                } else {
                    "an Apply with Join enters a stored input state that holds no body"
                });
            }
        }
        for message in messages {
            super::error(
                findings,
                id,
                crate::rule!("design.join-input-holds-no-target-body", "{message}"),
            );
        }
    }
}

/// The bodies of a stored state, by id; `None` where a chain does not resolve.
fn input_bodies<'a>(
    states: &States<'a>,
    state: &Stored<'a>,
    arena: &BTreeMap<&'a str, &'a Body>,
) -> Option<BTreeMap<&'a str, &'a Body>> {
    let current = |extent: &Extent<'a>| {
        extent
            .state
            .bodies
            .iter()
            .filter_map(|body| Some((body.as_str(), *arena.get(body.as_str())?)))
            .collect::<Vec<_>>()
    };
    match state {
        Stored::Extents(extents) => {
            Some(extents.iter().flat_map(|extent| current(extent)).collect())
        }
        Stored::Evaluation(evaluation) => {
            let chain = states.chain(evaluation)?;
            let mut bodies: BTreeMap<&str, &Body> =
                chain.bottom.into_iter().flat_map(current).collect();
            for (records, removed) in chain.layers.iter().rev() {
                bodies.retain(|body, _| !removed.contains(body));
                bodies.extend(records.bodies.iter().map(|body| (body.id.as_str(), body)));
            }
            Some(bodies)
        }
    }
}

/// Whether one of the `bodies` of a stored state has no region there. A body
/// whose mark says that the document leaves a region out does not count.
fn holds_emptied_body<'a>(
    states: &States<'a>,
    state: &Stored<'a>,
    bodies: &BTreeMap<&'a str, &'a Body>,
    regions_of: &BTreeMap<&'a str, Vec<&'a str>>,
) -> bool {
    let current = |extent: &Extent<'a>| {
        extent
            .state
            .bodies
            .iter()
            .filter_map(|body| Some((body.as_str(), regions_of.get(body.as_str())?)))
            .flat_map(|(body, regions)| regions.iter().map(move |region| (*region, body)))
            .collect::<Vec<_>>()
    };
    let owners: BTreeMap<&str, &str> = match state {
        Stored::Extents(extents) => extents.iter().flat_map(|extent| current(extent)).collect(),
        Stored::Evaluation(evaluation) => {
            let Some(chain) = states.chain(evaluation) else {
                return false;
            };
            let mut owners: BTreeMap<&str, &str> =
                chain.bottom.into_iter().flat_map(current).collect();
            for (records, removed) in chain.layers.iter().rev() {
                owners.retain(|region, _| !removed.contains(region));
                owners.extend(
                    records
                        .regions
                        .iter()
                        .map(|region| (region.id.as_str(), region.body.as_str())),
                );
            }
            owners
        }
    };
    let filled: BTreeSet<&str> = owners.into_values().collect();
    bodies
        .iter()
        .any(|(id, body)| body.unstated.is_none() && !filled.contains(id))
}

/// Whether `operation` builds a solid: a solid or thin-walled result of a
/// swept, primitive, or implicit solid, a rib, a thickening, or a boundary
/// fill.
fn builds_solid(operation: &FeatureOperation) -> bool {
    let solid =
        |output: &SolidOutput| matches!(output.body, Some(BodyForm::Solid | BodyForm::Thin(_)));
    match operation {
        FeatureOperation::Extrude(op) => solid(&op.output),
        FeatureOperation::Revolve(op) => solid(&op.output),
        FeatureOperation::Sweep(op) => solid(&op.output),
        FeatureOperation::HelicalSweep(op) => solid(&op.output),
        FeatureOperation::Primitive(op) => solid(&op.output),
        FeatureOperation::Loft(op) => solid(&op.output),
        FeatureOperation::ImplicitSweep(op) => solid(&op.output),
        FeatureOperation::Rib(_)
        | FeatureOperation::Thicken(_)
        | FeatureOperation::BoundaryFill(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;

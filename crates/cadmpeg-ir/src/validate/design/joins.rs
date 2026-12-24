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

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::design::feature::{boolean_field, BooleanField, FeatureOperation};
use crate::design::options::{BodyForm, Boolean, BooleanOp, SolidOutput};
use crate::design::selection::Anchor;
use crate::index::FastBuildHasher;
use crate::report::check::Finding;
use crate::topology::{Body, BodyKind};

use super::index::DesignIndex;
use super::selections::{anchored_states, Site, Stored};
use super::states::{Extent, States};
use super::Holder;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

static INPUT: Anchor = Anchor::Input;

/// Checks every feature whose definition, in the configuration of a stored
/// input state, joins.
pub(super) fn check<'a>(index: &DesignIndex<'a>, states: &States<'a>, findings: &mut Vec<Finding>) {
    let records = &index.records;
    let ir = records.ir;
    let mut arena: FastMap<&'a str, &'a Body> =
        FastMap::with_capacity_and_hasher(ir.geometry.bodies.len(), FastBuildHasher::default());
    for body in &ir.geometry.bodies {
        arena.insert(body.id.as_str(), body);
    }
    let mut regions_of: Option<FastMap<&'a str, Vec<&'a str>>> = None;
    let mut eval_memo: FastMap<&'a str, Option<(bool, bool)>> =
        FastMap::with_hasher(FastBuildHasher::default());
    let mut emptied_memo: FastMap<&'a str, bool> = FastMap::with_hasher(FastBuildHasher::default());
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
            let Some((has_any, has_solid)) =
                input_body_presence(states, &state, &arena, &mut eval_memo)
            else {
                continue;
            };
            let solid = builds_solid(operation);
            let joinable = if solid {
                has_solid
                    || (has_any && {
                        let regions = regions_of.get_or_insert_with(|| {
                            let mut map: FastMap<&'a str, Vec<&'a str>> =
                                FastMap::with_hasher(FastBuildHasher::default());
                            for region in &ir.geometry.regions {
                                map.entry(region.body.as_str())
                                    .or_default()
                                    .push(region.id.as_str());
                            }
                            map
                        });
                        holds_emptied_body(states, &state, &arena, regions, &mut emptied_memo)
                    })
            } else {
                has_any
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

/// `(has_any_body, has_solid_or_general_body)` for a stored state; `None`
/// where a chain does not resolve.
fn input_body_presence<'a>(
    states: &States<'a>,
    state: &Stored<'a>,
    arena: &FastMap<&'a str, &'a Body>,
    memo: &mut FastMap<&'a str, Option<(bool, bool)>>,
) -> Option<(bool, bool)> {
    match state {
        Stored::Extents(extents) => {
            let mut has_any = false;
            for body in extents.iter().flat_map(|extent| &extent.state.bodies) {
                if let Some(body) = arena.get(body.as_str()).copied() {
                    has_any = true;
                    if matches!(body.kind, BodyKind::Solid | BodyKind::General) {
                        return Some((true, true));
                    }
                }
            }
            Some((has_any, false))
        }
        Stored::Evaluation(evaluation) => {
            if let Some(&cached) = memo.get(evaluation) {
                return cached;
            }
            let result = states
                .chain(evaluation)
                .map(|chain| chain_body_presence(chain.layers.as_slice(), chain.bottom, arena));
            memo.insert(evaluation, result);
            result
        }
    }
}

/// Top-down short-circuit walk matching bottom-up replay of `layers` over
/// `bottom`: tracks shadowed/removed ids from newest layer down so the last
/// entry for each body id decides its kind and returns early once a solid or
/// general body is found.
fn chain_body_presence<'a>(
    layers: &[(&'a crate::document::Topology, &FastSet<&'a str>)],
    bottom: Option<&Extent<'a>>,
    arena: &FastMap<&'a str, &'a Body>,
) -> (bool, bool) {
    let mut shadowed: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
    let mut has_any = false;
    for &(records, removed) in layers {
        for body in records.bodies.iter().rev() {
            let id = body.id.as_str();
            if shadowed.insert(id) {
                has_any = true;
                if matches!(body.kind, BodyKind::Solid | BodyKind::General) {
                    return (true, true);
                }
            }
        }
        shadowed.extend(removed.iter().copied());
    }
    if let Some(extent) = bottom {
        for body in &extent.state.bodies {
            let id = body.as_str();
            if !shadowed.contains(id) {
                if let Some(body) = arena.get(id).copied() {
                    has_any = true;
                    if matches!(body.kind, BodyKind::Solid | BodyKind::General) {
                        return (true, true);
                    }
                }
            }
        }
    }
    (has_any, false)
}

/// Whether one of the bodies of a stored state has no region there. A body
/// whose mark says that the document leaves a region out does not count.
fn holds_emptied_body<'a>(
    states: &States<'a>,
    state: &Stored<'a>,
    arena: &FastMap<&'a str, &'a Body>,
    regions_of: &FastMap<&'a str, Vec<&'a str>>,
    memo: &mut FastMap<&'a str, bool>,
) -> bool {
    let current_bodies = |extent: &Extent<'a>| {
        extent
            .state
            .bodies
            .iter()
            .filter_map(|body| Some((body.as_str(), *arena.get(body.as_str())?)))
    };
    let current_owners = |extent: &Extent<'a>| {
        extent
            .state
            .bodies
            .iter()
            .filter_map(|body| Some((body.as_str(), regions_of.get(body.as_str())?)))
            .flat_map(|(body, regions)| regions.iter().map(move |region| (*region, body)))
    };
    let (bodies, owners): (FastMap<&'a str, &'a Body>, FastMap<&'a str, &'a str>) = match state {
        Stored::Extents(extents) => {
            let mut bodies: FastMap<&'a str, &'a Body> =
                FastMap::with_hasher(FastBuildHasher::default());
            let mut owners: FastMap<&'a str, &'a str> =
                FastMap::with_hasher(FastBuildHasher::default());
            for extent in extents {
                bodies.extend(current_bodies(extent));
                owners.extend(current_owners(extent));
            }
            (bodies, owners)
        }
        Stored::Evaluation(evaluation) => {
            if let Some(&cached) = memo.get(evaluation) {
                return cached;
            }
            let Some(chain) = states.chain(evaluation) else {
                memo.insert(evaluation, false);
                return false;
            };
            let mut bodies: FastMap<&'a str, &'a Body> =
                FastMap::with_hasher(FastBuildHasher::default());
            let mut owners: FastMap<&'a str, &'a str> =
                FastMap::with_hasher(FastBuildHasher::default());
            if let Some(extent) = chain.bottom {
                bodies.extend(current_bodies(extent));
                owners.extend(current_owners(extent));
            }
            for (records, removed) in chain.layers.iter().rev() {
                bodies.retain(|body, _| !removed.contains(body));
                bodies.extend(records.bodies.iter().map(|body| (body.id.as_str(), body)));
                owners.retain(|region, _| !removed.contains(region));
                owners.extend(
                    records
                        .regions
                        .iter()
                        .map(|region| (region.id.as_str(), region.body.as_str())),
                );
            }
            let emptied = has_unfilled_marked_body(&bodies, owners);
            memo.insert(evaluation, emptied);
            return emptied;
        }
    };
    has_unfilled_marked_body(&bodies, owners)
}

fn has_unfilled_marked_body<'a>(
    bodies: &FastMap<&'a str, &'a Body>,
    owners: FastMap<&'a str, &'a str>,
) -> bool {
    let mut filled: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
    filled.extend(owners.into_values());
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

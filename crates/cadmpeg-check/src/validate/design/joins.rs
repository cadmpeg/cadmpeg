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

use cadmpeg_ir::design::evaluation::StateDelta;
use cadmpeg_ir::design::feature::{BooleanField, FeatureOperation};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::topology::BodyKind;

use super::index::DesignIndex;
use super::selections::{anchored_states, Site, Stored};
use super::states::{Extent, States};
use super::Holder;
use cadmpeg_ir::queries::states::Arena;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

static INPUT: Anchor = Anchor::Input;

pub(super) fn check<'a>(
    index: &DesignIndex<'a>,
    ids: &cadmpeg_ir::index::ModelIndex<'_>,
    states: &States<'a>,
    findings: &mut Vec<Finding>,
) {
    let records = &index.records;
    let ir = records.ir;
    let mut regions_of: Option<FastMap<&'a str, Vec<&'a str>>> = None;
    let mut eval_memo: FastMap<&'a str, Option<(bool, bool)>> =
        FastMap::with_hasher(FastBuildHasher::default());
    let mut emptied_memo: FastMap<&'a str, bool> = FastMap::with_hasher(FastBuildHasher::default());
    let join_overrides = join_override_features(ir);
    for feature in &ir.design.features {
        let id = feature.id.as_str();
        if !is_join(&feature.definition.operation) && !join_overrides.contains(id) {
            continue;
        }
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
            if !is_join(operation) {
                continue;
            }
            let Some((has_any, has_solid)) =
                input_body_presence(states, &state, ids, &mut eval_memo)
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
                        holds_emptied_body(states, &state, ids, regions, &mut emptied_memo)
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
                cadmpeg_ir::rule!("design.join-input-holds-no-target-body", "{message}"),
            );
        }
    }
}

fn input_body_presence<'a>(
    states: &States<'a>,
    state: &Stored<'a>,
    ids: &cadmpeg_ir::index::ModelIndex<'_>,
    memo: &mut FastMap<&'a str, Option<(bool, bool)>>,
) -> Option<(bool, bool)> {
    match state {
        Stored::Extents(extents) => {
            let mut has_any = false;
            for body in extents.iter().flat_map(|extent| &extent.state.bodies) {
                if let Some(body) = ids.bodies(body.as_str(), cadmpeg_ir::index::StandardIndex) {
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
            let result = states.chain(evaluation).map(|chain| {
                chain_body_presence(chain.layers.as_slice(), chain.bottom, |id| {
                    ids.bodies(id, cadmpeg_ir::index::StandardIndex)
                        .map(|body| body.kind)
                })
            });
            memo.insert(evaluation, result);
            result
        }
    }
}

fn chain_body_presence<'a>(
    layers: &[(&'a StateDelta, &FastMap<&'a str, u16>)],
    bottom: Option<&Extent<'a>>,
    body_kind: impl Fn(&str) -> Option<BodyKind>,
) -> (bool, bool) {
    let mut shadowed: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
    let mut has_any = false;
    for &(delta, _) in layers {
        for body in delta.records.bodies.iter().rev() {
            let id = body.id.as_str();
            if shadowed.insert(id) {
                has_any = true;
                if matches!(body.kind, BodyKind::Solid | BodyKind::General) {
                    return (true, true);
                }
            }
        }
        shadowed.extend(delta.removed_bodies().map(cadmpeg_ir::ids::BodyId::as_str));
    }
    if let Some(extent) = bottom {
        for body in &extent.state.bodies {
            let id = body.as_str();
            if !shadowed.contains(id) {
                if let Some(kind) = body_kind(id) {
                    has_any = true;
                    if matches!(kind, BodyKind::Solid | BodyKind::General) {
                        return (true, true);
                    }
                }
            }
        }
    }
    (has_any, false)
}

fn holds_emptied_body<'a>(
    states: &States<'a>,
    state: &Stored<'a>,
    ids: &cadmpeg_ir::index::ModelIndex<'_>,
    regions_of: &FastMap<&'a str, Vec<&'a str>>,
    memo: &mut FastMap<&'a str, bool>,
) -> bool {
    let current_bodies = |extent: &Extent<'a>| {
        extent.state.bodies.iter().filter_map(|body| {
            Some((
                body.as_str(),
                ids.bodies(body.as_str(), cadmpeg_ir::index::StandardIndex)?
                    .unstated
                    .is_none(),
            ))
        })
    };
    let current_owners = |extent: &Extent<'a>| {
        extent
            .state
            .bodies
            .iter()
            .filter_map(|body| Some((body.as_str(), regions_of.get(body.as_str())?)))
            .flat_map(|(body, regions)| regions.iter().map(move |region| (*region, body)))
    };
    let (bodies, owners): (FastMap<&'a str, bool>, FastMap<&'a str, &'a str>) = match state {
        Stored::Extents(extents) => {
            let mut bodies: FastMap<&'a str, bool> =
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
            let mut bodies: FastMap<&'a str, bool> =
                FastMap::with_hasher(FastBuildHasher::default());
            let mut owners: FastMap<&'a str, &'a str> =
                FastMap::with_hasher(FastBuildHasher::default());
            if let Some(extent) = chain.bottom {
                bodies.extend(current_bodies(extent));
                owners.extend(current_owners(extent));
            }
            for (delta, removed) in chain.layers.iter().rev() {
                let records = &delta.records;
                for body in delta.removed_bodies() {
                    bodies.remove(body.as_str());
                }
                bodies.extend(
                    records
                        .bodies
                        .iter()
                        .map(|body| (body.id.as_str(), body.unstated.is_none())),
                );
                owners.retain(|region, _| {
                    removed
                        .get(region)
                        .is_none_or(|m| m & Arena::Region.bit() == 0)
                });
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
    bodies: &FastMap<&'a str, bool>,
    owners: FastMap<&'a str, &'a str>,
) -> bool {
    let mut filled: FastSet<&'a str> = FastSet::with_hasher(FastBuildHasher::default());
    filled.extend(owners.into_values());
    bodies
        .iter()
        .any(|(id, &stated)| stated && !filled.contains(id))
}

fn is_join(operation: &FeatureOperation) -> bool {
    matches!(
        operation.boolean(),
        BooleanField::Stated(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    )
}

fn join_override_features(ir: &CadIr) -> FastSet<&str> {
    let mut joined: FastSet<&str> = FastSet::with_hasher(FastBuildHasher::default());
    for configuration in &ir.design.configurations {
        for (feature_id, state) in &configuration.overrides.features {
            if state
                .definition
                .as_ref()
                .is_some_and(|definition| is_join(&definition.operation))
            {
                joined.insert(feature_id.as_str());
            }
        }
    }
    joined
}

fn builds_solid(operation: &FeatureOperation) -> bool {
    matches!(
        operation,
        FeatureOperation::Rib(_) | FeatureOperation::Thicken(_) | FeatureOperation::BoundaryFill(_)
    ) || operation
        .solid_output()
        .is_some_and(|output| matches!(output.body, Some(BodyForm::Solid | BodyForm::Thin(_))))
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! How the result of a feature combines with the bodies, by the bodies of
//! the stored states before and after it, where its record does not state it.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus, StateBase};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::refs::{Evaluated, Position};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::queries::state_view::{
    evaluation_holds, is_usable_chain, StateBodies, StateChains,
};
use cadmpeg_ir::topology::{Body, BodyKind, Face, Unstated};

use super::super::ops::{BOOLEAN_FIELD, OWN_BOOLEAN_FIELD, UNREAD_BOOLEAN};

pub(in crate::design_v11) struct Settled<'a> {
    pub(in crate::design_v11) scope: &'a ProductDefinitionId,
    pub(in crate::design_v11) evaluations: Vec<&'a Evaluation>,
    pub(in crate::design_v11) configuration: Option<&'a ConfigurationId>,
    pub(in crate::design_v11) current: (&'a Position, &'a [BodyId]),
    pub(in crate::design_v11) current_status: EvaluationStatus,
    pub(in crate::design_v11) faces: &'a [Face],
    pub(in crate::design_v11) alone: HashSet<FeatureId>,
}

struct After<'a> {
    bodies: HashSet<&'a str, FastBuildHasher>,
    evaluation: Option<&'a Evaluation>,
}

pub(in crate::design_v11) fn settle(
    features: &mut [Feature],
    states: &Settled<'_>,
    limits: &ResourceLimits,
    unread: &mut Vec<(FeatureId, &'static str)>,
    adds: impl Fn(&Feature) -> bool,
) -> Vec<FeatureId> {
    let after = states_after(states, limits);
    let mut settled = Vec::new();
    for (index, feature) in features.iter().enumerate() {
        let named = unread
            .iter()
            .any(|(id, operand)| *operand == UNREAD_BOOLEAN && *id == feature.id);
        if !named || !adds(feature) {
            continue;
        }
        let own = after.get(&feature.id);
        let before = state_before(&features[..index], &after);
        let stored = before
            .zip(own)
            .and_then(|(before, own)| combination(before, own, &feature.id, states.faces));
        let alone = states.alone.contains(&feature.id);
        if let Some(boolean) = stored.or_else(|| alone.then_some(Boolean::NewBody)) {
            settled.push((index, boolean));
        }
    }
    let mut stated = Vec::new();
    for (index, boolean) in settled {
        let feature = &mut features[index];
        let Some(output) = feature.definition.operation.solid_output_mut() else {
            continue;
        };
        output.boolean = Some(boolean);
        unread.retain(|(id, operand)| *operand != UNREAD_BOOLEAN || *id != feature.id);
        if feature.unstated == Some(Unstated::Members)
            && unread.iter().all(|(id, _)| *id != feature.id)
        {
            feature.unstated = None;
        }
        stated.push(feature.id.clone());
    }
    stated
}

/// Makes a body of its own of each feature that joins a solid where the stored state before it holds
/// none, and gives these features, each with the field of its Boolean.
pub(in crate::design_v11) fn separate_joins(
    features: &mut [Feature],
    states: &Settled<'_>,
    limits: &ResourceLimits,
    bodies: &[Body],
) -> Vec<(FeatureId, &'static str)> {
    let after = states_after(states, limits);
    let stored = states.evaluations.iter();
    let stored = stored.filter_map(|evaluation| evaluation.content.as_ref());
    let stored = stored.flat_map(|content| &content.delta.records.bodies);
    let solids = bodies.iter().chain(stored);
    let solids = solids.filter(|body| matches!(body.kind, BodyKind::Solid | BodyKind::General));
    let solids = solids.map(|body| body.id.as_str()).collect::<HashSet<_>>();
    let mut separate = Vec::new();
    for index in 0..features.len() {
        let before = state_before(&features[..index], &after);
        if before.is_none_or(|before| before.bodies.iter().any(|body| solids.contains(body))) {
            continue;
        }
        let feature = &mut features[index];
        let (boolean, field) =
            if let FeatureOperation::Thicken(thicken) = &mut feature.definition.operation {
                (thicken.boolean.as_mut(), OWN_BOOLEAN_FIELD)
            } else {
                let output = feature.definition.operation.solid_output_mut();
                (
                    output.and_then(|output| output.boolean.as_mut()),
                    BOOLEAN_FIELD,
                )
            };
        let joins = |boolean: &&mut Boolean| {
            let join = BooleanOp::Join;
            matches!(boolean, Boolean::Apply { op, .. } if *op == join)
        };
        if let Some(boolean) = boolean.filter(joins) {
            *boolean = Boolean::NewBody;
            separate.push((feature.id.clone(), field));
        }
    }
    separate
}

/// The stored state after the last of the features `earlier` that changes a state.
fn state_before<'s, 'a>(
    earlier: &[Feature],
    after: &'s HashMap<&'a FeatureId, After<'a>>,
) -> Option<&'s After<'a>> {
    let last = earlier.iter().rev().find(|earlier| {
        let curve = matches!(earlier.definition.operation, FeatureOperation::Curve(_));
        !earlier.is_stateless() && (!curve || after.contains_key(&earlier.id))
    });
    after.get(&last?.id)
}

fn combination(
    before: &After<'_>,
    after: &After<'_>,
    feature: &FeatureId,
    faces: &[Face],
) -> Option<Boolean> {
    if after.bodies.is_subset(&before.bodies) {
        return Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        });
    }
    let kept = before.bodies.is_subset(&after.bodies);
    (kept && unchanged(before, after, feature, faces)).then_some(Boolean::NewBody)
}

fn unchanged(before: &After<'_>, after: &After<'_>, feature: &FeatureId, faces: &[Face]) -> bool {
    let Some(content) = before
        .evaluation
        .and_then(|evaluation| evaluation.content.as_ref())
    else {
        return false;
    };
    let based = match &content.base {
        StateBase::Evaluation(id) => after.evaluation.is_some_and(|after| after.id == *id),
        StateBase::Current(position) => {
            after.evaluation.is_none() && position.feature() == Some(feature)
        }
        StateBase::Empty => false,
    };
    let records = &content.delta.records;
    let current = matches!(content.base, StateBase::Current(_));
    let restated = |face: &Face| {
        faces.iter().any(|now| {
            (&now.id, &now.shell, now.sense, &now.loops)
                == (&face.id, &face.shell, face.sense, &face.loops)
        })
    };
    based
        && records.bodies.is_empty()
        && records.edges.is_empty()
        && records.loops.is_empty()
        && records.coedges.is_empty()
        && (records.faces.is_empty() || (current && records.faces.iter().all(restated)))
}

fn states_after<'a>(
    states: &Settled<'a>,
    limits: &ResourceLimits,
) -> HashMap<&'a FeatureId, After<'a>> {
    let (at, current) = states.current;
    let mut bodies = StateBodies::new(
        states.evaluations.iter().copied(),
        [(states.scope, at, current)],
    );
    let mut chains = StateChains::new(states.evaluations.iter().copied(), [(states.scope, at, ())]);
    let mut after = HashMap::new();
    if states.current_status == EvaluationStatus::Current {
        if let Some(feature) = at.feature() {
            after.insert(
                feature,
                After {
                    bodies: current.iter().map(BodyId::as_str).collect(),
                    evaluation: None,
                },
            );
        }
    }
    for (index, &evaluation) in states.evaluations.iter().enumerate() {
        if !evaluation_holds(states.scope, states.configuration, evaluation) {
            continue;
        }
        let Evaluated::State(position) = &evaluation.of else {
            continue;
        };
        let Some(feature) = position.feature() else {
            continue;
        };
        if !chains.chain(index, limits).is_ok_and(|chain| {
            is_usable_chain(states.scope, states.configuration, &chain, |()| {
                states.current_status == EvaluationStatus::Current
            })
        }) {
            continue;
        }
        if let Ok(held) = bodies.at(index, limits) {
            after.entry(feature).or_insert_with(|| After {
                bodies: held.clone(),
                evaluation: Some(evaluation),
            });
        }
    }
    after
}

pub(in crate::design_v11) fn sole_makers(
    geometry: &Topology,
    current: &[BodyId],
    makers: &HashMap<&FaceId, &FeatureId>,
) -> HashSet<FeatureId> {
    let owners = geometry.body_owners();
    let mut sole = HashMap::<&BodyId, Option<&FeatureId>>::new();
    for face in &geometry.faces {
        let body = owners.of_face(face);
        let Some(body) = body.filter(|body| current.contains(body)) else {
            continue;
        };
        let maker = makers.get(&face.id).copied();
        let held = sole.entry(body).or_insert(maker);
        if *held != maker {
            *held = None;
        }
    }
    sole.into_values().flatten().cloned().collect()
}

#[cfg(test)]
mod tests;

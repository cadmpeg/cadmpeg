// SPDX-License-Identifier: Apache-2.0
//! How the result of a feature combines with the bodies, by the bodies of
//! the stored states before and after it, where its record does not state it.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::edit::state_view::StateBodies;
use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus, StateBase};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::topology::{Face, Unstated};

use super::super::ops::UNREAD_BOOLEAN;

/// The states of the active configuration that the settlement reads.
pub(in crate::design_v11) struct Settled<'a> {
    pub(in crate::design_v11) scope: &'a ProductDefinitionId,
    pub(in crate::design_v11) evaluations: Vec<&'a Evaluation>,
    pub(in crate::design_v11) configuration: Option<&'a ConfigurationId>,
    /// The position and the bodies of the current state.
    pub(in crate::design_v11) current: (&'a Position, &'a [BodyId]),
    /// The faces of the current state.
    pub(in crate::design_v11) faces: &'a [Face],
    /// The features that made every face of a body of the current state.
    pub(in crate::design_v11) alone: HashSet<FeatureId>,
}

/// The state after one feature.
struct After<'a> {
    bodies: HashSet<&'a str, FastBuildHasher>,
    evaluation: Option<&'a Evaluation>,
}

/// States the Boolean of each feature of `features` that `unread` names for
/// [`UNREAD_BOOLEAN`], that `adds` material, and whose states before and
/// after it settle it, and drops the entry. The result is the features so
/// settled.
///
/// Where these states do not settle it, a feature that made every face of a
/// current body made that body: a join keeps faces of the bodies that it joins.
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
        let earlier = features[..index].iter().rev().find(|earlier| {
            // A curve holds no body, so a state is not stored after each.
            let curve = matches!(earlier.definition.operation, FeatureOperation::Curve(_));
            !earlier.is_stateless() && (!curve || after.contains_key(&earlier.id))
        });
        let before = earlier.and_then(|earlier| after.get(&earlier.id));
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

/// A new body where the feature adds bodies and changes no earlier one; a
/// join where it adds none.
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

/// Whether the state `before` differs from the state `after` `feature` only
/// by records that it does not hold. Its evaluation states the difference
/// where its base is the state `after`. A face that the difference states again
/// with the shell, the sense and the loops that it has in `faces`, the faces
/// of the current state, has the same boundary there: its surface carrier is
/// another record.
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
            after.evaluation.is_none() && feature_of(position) == Some(feature)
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

/// The bodies of the state after each feature.
fn states_after<'a>(
    states: &Settled<'a>,
    limits: &ResourceLimits,
) -> HashMap<&'a FeatureId, After<'a>> {
    let (at, current) = states.current;
    let mut bodies = StateBodies::new(
        states.evaluations.iter().copied(),
        [(states.scope, at, current)],
    );
    let mut after = HashMap::new();
    if let Some(feature) = feature_of(at) {
        after.insert(
            feature,
            After {
                bodies: current.iter().map(BodyId::as_str).collect(),
                evaluation: None,
            },
        );
    }
    for (index, &evaluation) in states.evaluations.iter().enumerate() {
        if evaluation.configuration.as_ref() != states.configuration
            || evaluation.status != EvaluationStatus::Current
        {
            continue;
        }
        let Evaluated::State(position) = &evaluation.of else {
            continue;
        };
        let Some(feature) = feature_of(position) else {
            continue;
        };
        if let Ok(held) = bodies.at(index, limits) {
            after.entry(feature).or_insert_with(|| After {
                bodies: held.clone(),
                evaluation: Some(evaluation),
            });
        }
    }
    after
}

/// The features of `makers`, which gives the maker of each face that has one,
/// that made every face of one of `current`, bodies of `geometry`.
pub(in crate::design_v11) fn sole_makers(
    geometry: &Topology,
    current: &[BodyId],
    makers: &HashMap<&FaceId, &FeatureId>,
) -> HashSet<FeatureId> {
    let regions = geometry
        .shells
        .iter()
        .map(|shell| (&shell.id, &shell.region));
    let regions = regions.collect::<HashMap<_, _>>();
    let bodies = geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body));
    let bodies = bodies.collect::<HashMap<_, _>>();
    let mut sole = HashMap::<&BodyId, Option<&FeatureId>>::new();
    for face in &geometry.faces {
        let body = regions
            .get(&face.shell)
            .and_then(|region| bodies.get(region));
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

fn feature_of(position: &Position) -> Option<&FeatureId> {
    match position {
        Position::After(Member::Feature(feature)) => Some(feature),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

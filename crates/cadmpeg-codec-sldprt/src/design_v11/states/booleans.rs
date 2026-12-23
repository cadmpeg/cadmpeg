// SPDX-License-Identifier: Apache-2.0
//! How the result of a feature combines with the bodies, by the bodies of
//! the stored states before and after it, where its record does not state it.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus, StateBase};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId, FeatureId};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SolidOutput, Targets};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Unstated;

use super::super::ops::UNREAD_BOOLEAN;

/// The states of the active configuration that the settlement reads.
pub(in crate::design_v11) struct Settled<'a> {
    pub(in crate::design_v11) evaluations: Vec<&'a Evaluation>,
    pub(in crate::design_v11) configuration: Option<&'a ConfigurationId>,
    /// The position and the bodies of the current state.
    pub(in crate::design_v11) current: (&'a Position, &'a [BodyId]),
}

/// The state after one feature.
struct After<'a> {
    bodies: HashSet<&'a BodyId>,
    evaluation: Option<&'a Evaluation>,
}

/// States the Boolean of each feature of `features` that `unread` names for
/// [`UNREAD_BOOLEAN`], that `adds` material, and whose states before and
/// after it settle it, and drops the entry. The result is the features so
/// settled.
pub(in crate::design_v11) fn settle(
    features: &mut [Feature],
    states: &Settled<'_>,
    unread: &mut Vec<(FeatureId, &'static str)>,
    adds: impl Fn(&Feature) -> bool,
) -> Vec<FeatureId> {
    let after = states_after(states);
    let mut settled = Vec::new();
    for (index, feature) in features.iter().enumerate() {
        let named = unread
            .iter()
            .any(|(id, operand)| *operand == UNREAD_BOOLEAN && *id == feature.id);
        if !named || !adds(feature) {
            continue;
        }
        let Some(own) = after.get(&feature.id) else {
            continue;
        };
        let earlier = features[..index]
            .iter()
            .rev()
            .find(|earlier| !super::stateless(earlier));
        let Some(before) = earlier.and_then(|earlier| after.get(&earlier.id)) else {
            continue;
        };
        if let Some(boolean) = combination(before, own, &feature.id) {
            settled.push((index, boolean));
        }
    }
    let mut stated = Vec::new();
    for (index, boolean) in settled {
        let feature = &mut features[index];
        let Some(output) = output(&mut feature.definition.operation) else {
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
fn combination(before: &After<'_>, after: &After<'_>, feature: &FeatureId) -> Option<Boolean> {
    if after.bodies.is_subset(&before.bodies) {
        return Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        });
    }
    let kept = before.bodies.is_subset(&after.bodies);
    (kept && unchanged(before, after, feature)).then_some(Boolean::NewBody)
}

/// Whether the state `before` differs from the state `after` `feature` only
/// by records that it does not hold. Its evaluation states the difference
/// where its base is the state `after`.
fn unchanged(before: &After<'_>, after: &After<'_>, feature: &FeatureId) -> bool {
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
    based && records.bodies.is_empty() && records.faces.is_empty() && records.edges.is_empty()
}

/// The bodies of the state after each feature.
fn states_after<'a>(states: &Settled<'a>) -> HashMap<&'a FeatureId, After<'a>> {
    let (at, current) = states.current;
    let by_id = states
        .evaluations
        .iter()
        .map(|evaluation| (&evaluation.id, *evaluation))
        .collect::<HashMap<_, _>>();
    let mut bodies = HashMap::<&EvaluationId, HashSet<&BodyId>>::new();
    let mut after = HashMap::new();
    if let Some(feature) = feature_of(at) {
        after.insert(
            feature,
            After {
                bodies: current.iter().collect(),
                evaluation: None,
            },
        );
    }
    for &evaluation in &states.evaluations {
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
        // The evaluations from this one down to a base whose bodies are known.
        let mut chain = Vec::new();
        let mut next = evaluation;
        let mut held = loop {
            if let Some(held) = bodies.get(&next.id) {
                break Some(held.clone());
            }
            let Some(content) = &next.content else {
                break None;
            };
            if chain.len() > states.evaluations.len() {
                break None;
            }
            chain.push((&next.id, &content.delta));
            match &content.base {
                StateBase::Empty => break Some(HashSet::new()),
                StateBase::Current(position) => {
                    break (position == at).then(|| current.iter().collect());
                }
                StateBase::Evaluation(id) => match by_id.get(id) {
                    Some(base) => next = base,
                    None => break None,
                },
            }
        };
        for (id, delta) in chain.into_iter().rev() {
            let Some(held) = &mut held else { break };
            for removed in &delta.removed {
                if let RecordRef::Body(body) = removed {
                    held.remove(body);
                }
            }
            held.extend(delta.records.bodies.iter().map(|body| &body.id));
            bodies.insert(id, held.clone());
        }
        if let Some(held) = held {
            after.entry(feature).or_insert(After {
                bodies: held,
                evaluation: Some(evaluation),
            });
        }
    }
    after
}

fn feature_of(position: &Position) -> Option<&FeatureId> {
    match position {
        Position::After(Member::Feature(feature)) => Some(feature),
        _ => None,
    }
}

fn output(operation: &mut FeatureOperation) -> Option<&mut SolidOutput> {
    Some(match operation {
        FeatureOperation::Extrude(op) => &mut op.output,
        FeatureOperation::Revolve(op) => &mut op.output,
        FeatureOperation::Sweep(op) => &mut op.output,
        FeatureOperation::Loft(op) => &mut op.output,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;

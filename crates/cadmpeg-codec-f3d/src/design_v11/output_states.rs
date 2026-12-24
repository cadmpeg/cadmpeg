// SPDX-License-Identifier: Apache-2.0
//! The bodies that a feature makes or changes and that a later timeline item
//! consumes (§5.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::records::Records;
use super::states::Scope;
use super::stored::consumed::{PairBodies, ScopeBodies};
use crate::design::stored_results::history_bindings;
use crate::history::feature_outputs::{UNBOUND_BINDING, UNBOUND_SLOTS};
use crate::loss::F3dLossCode;

#[cfg(test)]
mod tests;

/// The bodies of a feature that `feature.output-body-unbound` reports.
pub(super) enum Unbound {
    /// The bodies of the changed slots that no current body has.
    Slots(Vec<BodyId>),
    /// Each result body of a Base Feature, of which one or more are not
    /// current.
    Base(Vec<BodyId>),
}

/// The bodies of each feature of `scope` that `feature.output-body-unbound`
/// reports. `pairs` holds the bodies that the body-map pairs select.
pub(super) fn unbound(
    records: &Records,
    scope: &Scope,
    pairs: &PairBodies,
) -> BTreeMap<FeatureId, Unbound> {
    let mut outputs = records
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            let stream = crate::ids::native_stream(&scope.id)?;
            let unbound = if scope.unbound_outputs.is_empty() {
                let bodies = history_bindings(scope, &records.design_body_bindings)?
                    .into_iter()
                    .map(|binding| {
                        let pair = (stream.to_owned(), binding.entity_suffix);
                        pairs.get(&pair).cloned().flatten()
                    })
                    .collect::<Option<Vec<_>>>()?;
                Unbound::Base(bodies)
            } else {
                Unbound::Slots(scope.unbound_outputs.clone())
            };
            Some(((stream, u64::from(scope.record_index)), unbound))
        })
        .collect::<HashMap<_, _>>();
    scope
        .items
        .iter()
        .filter_map(|(feature, (stream, record))| {
            let unbound = outputs.remove(&(stream.as_str(), *record))?;
            Some((feature.clone(), unbound))
        })
        .collect()
}

/// What the state after a feature gives of its [`Unbound`] bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stated {
    /// This number of the changed bodies.
    Slots(usize),
    /// Each result body of a Base Feature.
    Base,
}

/// The features whose bodies the stored states give.
#[derive(Debug, Default)]
pub(crate) struct StatedOutputs(BTreeMap<FeatureId, Stated>);

impl StatedOutputs {
    /// Reads the states of `scope` for the bodies of `unbound`. A feature of
    /// `inferred` is left out.
    pub(super) fn read(
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        scope: &Scope,
        unbound: &BTreeMap<FeatureId, Unbound>,
        inferred: &BTreeSet<FeatureId>,
    ) -> Result<Self, CodecError> {
        let mut stated = BTreeMap::new();
        let mut states = None;
        // Each stored state is based on the state after it, so the walk from
        // the last member finds that base in the cache of the resolver.
        for (at, member) in scope.members.iter().enumerate().rev() {
            let Member::Feature(feature) = member else {
                continue;
            };
            let Some(unbound) = unbound.get(feature).filter(|_| !inferred.contains(feature)) else {
                continue;
            };
            ctx.charge_entities(1, "read F3D feature outputs in stored states")?;
            let states = states.get_or_insert_with(|| ScopeBodies::new(ctx, ir, scope));
            let held = match unbound {
                Unbound::Slots(bodies) => Stated::Slots(held(states, at, bodies)),
                Unbound::Base(bodies) if held(states, at, bodies) == bodies.len() => Stated::Base,
                Unbound::Base(_) => continue,
            };
            stated.insert(feature.clone(), held);
        }
        Ok(Self(stated))
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// Takes the bodies that the states give from the losses that report them
    /// as unbound, and removes a loss that reports no other body.
    pub(crate) fn note(&self, losses: &mut Vec<LossNote>) {
        let unbound = F3dLossCode::FeatureOutputBodyUnbound.kind();
        losses.retain_mut(|loss| loss.code != unbound || self.leaves(&mut loss.message));
    }

    /// Whether `message` still reports a body, once it counts only the bodies
    /// that the states do not give.
    fn leaves(&self, message: &mut String) -> bool {
        let Some((head, reported)) = message.rsplit_once(" has ") else {
            return true;
        };
        // The label of an archive member can stand before the feature.
        let feature = head.rsplit_once(' ').map_or(head, |(_, feature)| feature);
        let stated = FeatureId::mint(feature)
            .ok()
            .and_then(|feature| self.0.get(&feature));
        match stated {
            None => true,
            Some(Stated::Base) => reported != UNBOUND_BINDING,
            Some(Stated::Slots(held)) => {
                let slots = reported.strip_suffix(UNBOUND_SLOTS);
                let Some(slots) = slots.and_then(|slots| slots.parse::<usize>().ok()) else {
                    return true;
                };
                let remaining = slots.saturating_sub(*held);
                *message = format!("{head} has {remaining}{UNBOUND_SLOTS}");
                remaining > 0
            }
        }
    }
}

/// The number of `bodies` that the state directly after the member at `at`
/// holds, in each configuration that stores one.
fn held(states: &mut ScopeBodies<'_, '_>, at: usize, bodies: &[BodyId]) -> usize {
    let mut held = bodies.iter().collect::<BTreeSet<_>>();
    let after = states.after_indices(at);
    if after.is_empty() {
        return 0;
    }
    for evaluation in after {
        let Some(state) = states.resolve(evaluation) else {
            return 0;
        };
        held.retain(|body| state.contains(body.as_str()));
    }
    held.len()
}

// SPDX-License-Identifier: Apache-2.0
//! The bodies that a feature makes or changes and that a later timeline item
//! consumes (§5.5).

use crate::history::scope_histories::ScopeHistories;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::records::Records;
use super::states::{Scope, Tails};
use super::stored::consumed::{PairBodies, ScopeBodies};
use crate::history::body_closures::stable_ref;
use crate::history::feature_outputs::{UNBOUND_BINDING, UNBOUND_SLOTS};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::derived_base::{derived_base_group, is_derived_base};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

#[cfg(test)]
mod tests;

/// What `feature.output-body-unbound` reports of a feature, after the number
/// of its slots without a body, where the state after it gives the others.
const UNSTATED_SLOTS: &str = " affected body slot(s) without a unique active body in its BREP namespace and without a body in the stored state after the feature.";

/// The bodies of a feature that `feature.output-body-unbound` reports.
pub(super) enum Unbound {
    /// The bodies of the changed slots that no current body has.
    Slots(Vec<BodyId>),
    /// Each result body of a Base Feature, of which one or more are not
    /// current.
    Base(Vec<BodyId>),
    /// The bodies of the changed slots of a derived base scope that no current
    /// body has, and those of them that the states of the scope insert.
    Derived {
        changed: Vec<BodyId>,
        inserted: Vec<BodyId>,
    },
}

/// The bodies that `feature.output-body-unbound` reports of the feature `id`.
/// The thread of a hole has an id and no timeline item.
pub(super) struct Reported {
    pub(super) id: FeatureId,
    pub(super) unbound: Unbound,
}

/// The bodies that `feature.output-body-unbound` can report, by the feature of
/// `scope` whose state after it is the state of their scope. `pairs` holds the
/// bodies that the body-map pairs select, and `scope_histories` the history of
/// each parameter scope. A scope whose history is an inference is left out.
pub(super) fn unbound(
    records: &Records,
    scope: &Scope,
    tails: &Tails<'_>,
    pairs: &PairBodies,
    scope_histories: &ScopeHistories,
) -> BTreeMap<FeatureId, Vec<Reported>> {
    let features = scope
        .items
        .iter()
        .map(|(feature, (stream, record))| ((stream.as_str(), *record), feature))
        .collect::<HashMap<_, _>>();
    // The hole that `parameters`, the scope of a thread, names, where the hole
    // takes the state of the thread.
    let hole = |stream, parameters: &DesignParameterScope| {
        let named = parameters.thread_construction()?.form.hole_reference()?;
        let hole = (stream, u64::from(named.value.get()));
        let tail = |key| Some((tails.get(&key)?.state?, tails.get(&key)?.history?));
        let own = tail((stream, u64::from(parameters.record_index)))?;
        (tail(hole)? == own).then_some(hole)
    };
    let mut out = BTreeMap::<_, Vec<_>>::new();
    let found = records
        .design_parameter_scopes
        .iter()
        .filter(|parameters| !parameters.history_inferred)
        .filter_map(|parameters| {
            let stream = cadmpeg_f3d_native::ids::native_stream(&parameters.id)?;
            let item = features.get(&(stream, u64::from(parameters.record_index)));
            let (feature, id) = match item {
                Some(feature) => (feature, (*feature).clone()),
                None => (
                    features.get(&hole(stream, parameters)?)?,
                    crate::record_ids::neutral_feature_id(parameters),
                ),
            };
            let unbound = if parameters.unbound_outputs.is_empty() {
                let bodies = parameters
                    .base_feature_construction()?
                    .body_entity_suffixes()
                    .map(|suffix| pairs.get(&(stream.to_owned(), suffix))?.clone())
                    .collect::<Option<Vec<_>>>()?;
                if bodies.iter().all(|body| scope.bodies.contains(body)) {
                    return None;
                }
                Unbound::Base(bodies)
            } else if is_derived_base(parameters) && parameters.derived_base_source.is_none() {
                Unbound::Derived {
                    changed: parameters.unbound_outputs.clone(),
                    inserted: inserted_outputs(records, parameters, scope_histories),
                }
            } else {
                Unbound::Slots(parameters.unbound_outputs.clone())
            };
            Some(((*feature).clone(), Reported { id, unbound }))
        });
    for (feature, reported) in found {
        out.entry(feature).or_default().push(reported);
    }
    out
}

/// The bodies of `parameters.unbound_outputs` that the states of its derived
/// base group insert. The other ones are revisions of earlier bodies.
fn inserted_outputs(
    records: &Records,
    parameters: &DesignParameterScope,
    scope_histories: &ScopeHistories,
) -> Vec<BodyId> {
    let group = derived_base_group(parameters, &records.design_parameter_scopes)
        .unwrap_or_else(|| vec![parameters]);
    let inserted = group
        .into_iter()
        .filter_map(|scope| {
            let bound = scope_histories.of(&scope.id);
            records.body_slots.inserted(scope, bound)
        })
        .flatten()
        .collect::<BTreeSet<_>>();
    parameters
        .unbound_outputs
        .iter()
        .filter(|body| stable_ref(body.as_str()).is_some_and(|slot| inserted.contains(&slot)))
        .cloned()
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
        unbound: &BTreeMap<FeatureId, Vec<Reported>>,
        inferred: &BTreeSet<FeatureId>,
    ) -> Self {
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
            let states = states.get_or_insert_with(|| ScopeBodies::new(ctx, ir, scope));
            for Reported { id, unbound } in unbound {
                let (Unbound::Slots(bodies)
                | Unbound::Base(bodies)
                | Unbound::Derived {
                    changed: bodies, ..
                }) = unbound;
                let held = states.held_after(at, &bodies.iter().collect());
                let held = match unbound {
                    Unbound::Slots(_) | Unbound::Derived { .. } if held > 0 => Stated::Slots(held),
                    Unbound::Base(bodies) if held == bodies.len() => Stated::Base,
                    _ => continue,
                };
                stated.insert(id.clone(), held);
            }
        }
        Self(stated)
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
                let Some(remaining) = slots.checked_sub(*held) else {
                    return true;
                };
                *message = format!("{head} has {remaining}{UNSTATED_SLOTS}");
                remaining > 0
            }
        }
    }
}

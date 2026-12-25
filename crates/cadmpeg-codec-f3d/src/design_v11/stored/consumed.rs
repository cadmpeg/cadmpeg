// SPDX-License-Identifier: Apache-2.0
//! Base Features whose bodies a later timeline item consumes (§5.10).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::state_view::StateBodies;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::super::state_picks::refresh_native_loss;
use super::super::states::Scope;
use super::UNREAD_BODIES;
use crate::loss::F3dLossCode;

/// The body that the body-map pairs of each `(stream, entity suffix)` select,
/// or `None` where they select several.
pub(in crate::design_v11) type PairBodies = BTreeMap<(String, u64), Option<BodyId>>;

/// The features whose operation [`restate`] states, each with the native
/// options that it keeps.
#[derive(Default)]
pub(crate) struct Restated(BTreeMap<FeatureId, BTreeSet<String>>);

impl Restated {
    /// Removes from `losses` what no longer holds for the restated features,
    /// removes these features from `incomplete`, and adds those that keep no
    /// native option to `cleared`.
    pub(crate) fn note(
        &self,
        losses: &mut Vec<LossNote>,
        incomplete: &mut BTreeSet<FeatureId>,
        cleared: &mut BTreeSet<FeatureId>,
    ) {
        let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
        for (id, remaining) in &self.0 {
            refresh_native_loss(losses, id, remaining);
            let message =
                format!("feature {id}: the design operation does not state {UNREAD_BODIES}.");
            losses.retain(|loss| loss.code != omitted || loss.message != message);
            incomplete.remove(id);
            if remaining.is_empty() {
                cleared.insert(id.clone());
            }
        }
    }
}

/// Records that a pair of `suffix` in `stream` selects `body`.
pub(in crate::design_v11) fn pair(
    pairs: &mut PairBodies,
    stream: &str,
    suffix: u64,
    body: &BodyId,
) {
    pairs
        .entry((stream.to_owned(), suffix))
        .and_modify(|held| {
            if held.as_ref() != Some(body) {
                *held = None;
            }
        })
        .or_insert_with(|| Some(body.clone()));
}

/// States the bodies of each native Base Feature of `scope` whose body entity
/// suffixes all select one body in `pairs`, where the state directly after
/// the feature holds each of these bodies and the latest stored state before
/// it holds none. Where no pair names some of the suffixes, and that state adds
/// as many other bodies, these are the bodies of those suffixes. Any other
/// feature stays native and keeps its losses.
pub(in crate::design_v11) fn restate(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scope: &Scope,
    pairs: &PairBodies,
    losses: &mut Vec<LossNote>,
) -> Result<Restated, CodecError> {
    let mut restated = Restated::default();
    let found = consumed_results(ctx, ir, scope, pairs)?;
    for Found {
        index,
        id,
        bodies,
        assumed,
    } in found.into_iter().rev()
    {
        let operation = &mut ir.design.features[index].definition.operation;
        let FeatureOperation::Native {
            native_options,
            source_settings,
            ..
        } = operation
        else {
            continue;
        };
        let mut native_options = std::mem::take(native_options);
        native_options.remove(&suffix_option());
        let remaining: BTreeSet<String> = native_options
            .keys()
            .map(|name| name.as_str().to_owned())
            .collect();
        *operation = FeatureOperation::Stored {
            bodies: Some(bodies),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            source_settings: std::mem::take(source_settings),
            native_options,
        };
        if let Some(suffixes) = unnamed(&assumed) {
            losses.push(F3dLossCode::FeatureBaseFeatureStateBodyAssumed.note(format!(
                "feature {id}: no body-map pair names {suffixes}; the state after the feature adds as many other bodies, which are read as its results (DR-4190)"
            )));
        }
        restated.0.insert(id, remaining);
    }
    Ok(restated)
}

/// A native Base Feature whose stored states give its bodies.
struct Found {
    /// The position of the feature in the design.
    index: usize,
    id: FeatureId,
    bodies: Vec<BodyId>,
    /// The body entity suffixes that no body-map pair names.
    assumed: BTreeSet<u64>,
}

/// The words of a loss that name `suffixes`, where there is one.
fn unnamed(suffixes: &BTreeSet<u64>) -> Option<String> {
    match suffixes.iter().collect::<Vec<_>>().as_slice() {
        [] => None,
        [suffix] => Some(format!("the body entity suffix {suffix}")),
        several => {
            let several = several
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            Some(format!(
                "the body entity suffixes {several}, and no record states which body each of them selects"
            ))
        }
    }
}

/// The features that [`restate`] states, last first.
fn consumed_results(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope,
    pairs: &PairBodies,
) -> Result<Vec<Found>, CodecError> {
    let mut found = Vec::new();
    let native = ir
        .design
        .features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| {
            let suffixes = suffixes(&feature.definition.operation)?;
            Some((&feature.id, (index, suffixes)))
        })
        .collect::<BTreeMap<_, _>>();
    if native.is_empty() {
        return Ok(found);
    }
    let mut states = None;
    // Each stored state is based on the state after it, so the walk from the
    // last member finds that base in the cache of the resolver.
    for (at, member) in scope.members.iter().enumerate().rev() {
        let Member::Feature(id) = member else {
            continue;
        };
        let (Some((stream, _)), Some((index, suffixes))) = (scope.items.get(id), native.get(id))
        else {
            continue;
        };
        let states = states.get_or_insert_with(|| ScopeBodies::new(ctx, ir, scope));
        let Some((bodies, assumed)) = selected(states, at, pairs, stream, suffixes) else {
            continue;
        };
        let distinct = bodies.iter().collect::<BTreeSet<_>>();
        if bodies.is_empty() || distinct.len() != bodies.len() {
            continue;
        }
        ctx.charge_entities(1, "state F3D consumed Base Feature bodies")?;
        if contributes(states, at, &distinct) {
            found.push(Found {
                index: *index,
                id: id.clone(),
                bodies,
                assumed,
            });
        }
    }
    Ok(found)
}

/// The body of each of `suffixes`, and the suffixes that no pair names. The
/// bodies of these are the other bodies that the state after the member at `at`
/// adds, in the order of their ids, where there are as many.
fn selected(
    states: &mut ScopeBodies<'_, '_>,
    at: usize,
    pairs: &PairBodies,
    stream: &str,
    suffixes: &[u64],
) -> Option<(Vec<BodyId>, BTreeSet<u64>)> {
    let mut named = Vec::with_capacity(suffixes.len());
    let mut assumed = BTreeSet::new();
    for suffix in suffixes {
        match pairs.get(&(stream.to_owned(), *suffix)) {
            Some(Some(body)) => named.push(Some(body.clone())),
            // The pairs of the suffix select several bodies.
            Some(None) => return None,
            None if assumed.insert(*suffix) => named.push(None),
            None => return None,
        }
    }
    let mut added = if assumed.is_empty() {
        BTreeSet::new()
    } else {
        inserted_bodies(states, at)?
    };
    for body in named.iter().flatten() {
        added.remove(body);
    }
    if added.len() != assumed.len() {
        return None;
    }
    let mut added = added.into_iter();
    let bodies = named
        .into_iter()
        .map(|body| body.or_else(|| added.next()))
        .collect::<Option<Vec<_>>>()?;
    Some((bodies, assumed))
}

pub(super) fn suffix_option() -> CodecName {
    cadmpeg_ir::codec_name!("f3d:body_entity_suffixes")
}

/// The body entity suffixes of a native Base Feature.
pub(in crate::design_v11) fn suffixes(operation: &FeatureOperation) -> Option<Vec<u64>> {
    let FeatureOperation::Native { native_options, .. } = operation else {
        return None;
    };
    let NativeOption::List(values) = native_options.get(&suffix_option())? else {
        return None;
    };
    values
        .iter()
        .map(|value| match value {
            NativeOption::Integer(Dimension::Literal(value)) => u64::try_from(*value).ok(),
            NativeOption::Text(Dimension::Literal(value)) => value.as_str().parse().ok(),
            _ => None,
        })
        .collect()
}

/// Whether the state directly after the member at `at`, in each configuration
/// that stores one, holds every one of `bodies`,
/// and the latest stated state before it holds none.
fn contributes(states: &mut ScopeBodies<'_, '_>, at: usize, bodies: &BTreeSet<&BodyId>) -> bool {
    let held = |state: &HashSet<&str, FastBuildHasher>| {
        bodies
            .iter()
            .filter(|body| state.contains(body.as_str()))
            .count()
    };
    let after = states.after_indices(at);
    if after.is_empty() {
        return false;
    }
    for eval_idx in after {
        let Some(state) = states.resolve(eval_idx) else {
            return false;
        };
        if held(state) != bodies.len() {
            return false;
        }
    }
    for before in (0..at).rev() {
        let earlier = states.after_indices(before);
        if earlier.is_empty() {
            continue;
        }
        for eval_idx in earlier {
            let Some(state) = states.resolve(eval_idx) else {
                return false;
            };
            if held(state) != 0 {
                return false;
            }
        }
        return true;
    }
    true
}

/// The bodies that the state directly after the member at `at` holds and the
/// latest stated state before it does not.
fn inserted_bodies(states: &mut ScopeBodies<'_, '_>, at: usize) -> Option<BTreeSet<BodyId>> {
    let after = states.after_indices(at);
    let [after_idx] = after.as_slice() else {
        return None;
    };
    let mut inserted: BTreeSet<&str> = states.resolve(*after_idx)?.iter().copied().collect();
    for before in (0..at).rev() {
        let earlier = states.after_indices(before);
        if let [before_idx] = earlier.as_slice() {
            let state = states.resolve(*before_idx)?;
            for body in state {
                inserted.remove(*body);
            }
            break;
        }
        if !earlier.is_empty() {
            return None;
        }
    }
    inserted
        .into_iter()
        .map(|body| BodyId::mint(body).ok())
        .collect()
}

/// The bodies of the stored states of a scope.
struct ScopeBodies<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    scope: &'a Scope,
    /// The evaluations with content of the state after each feature.
    evaluations: BTreeMap<&'a FeatureId, Vec<usize>>,
    bodies: StateBodies<'a>,
}

impl<'a, 'c> ScopeBodies<'a, 'c> {
    fn new(ctx: &'a DecodeContext<'c>, ir: &'a CadIr, scope: &'a Scope) -> Self {
        let mut evaluations = BTreeMap::<_, Vec<_>>::new();
        for (index, evaluation) in ir.design.evaluations.iter().enumerate() {
            if evaluation.scope != scope.definition || evaluation.content.is_none() {
                continue;
            }
            if let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of {
                evaluations.entry(feature).or_default().push(index);
            }
        }
        Self {
            ctx,
            scope,
            evaluations,
            bodies: ir.state_bodies(),
        }
    }

    /// The stored states after the member at `at`.
    fn after_indices(&self, at: usize) -> Vec<usize> {
        let Member::Feature(feature) = &self.scope.members[at] else {
            return Vec::new();
        };
        self.evaluations.get(feature).cloned().unwrap_or_default()
    }

    fn resolve(&mut self, index: usize) -> Option<&HashSet<&'a str, FastBuildHasher>> {
        self.bodies.at(index, &self.ctx.policy().limits).ok()
    }
}

#[cfg(test)]
mod tests;

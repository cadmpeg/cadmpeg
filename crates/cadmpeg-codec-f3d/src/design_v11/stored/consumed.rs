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
/// suffixes all select one body in `pairs`, or whose one suffix no pair names
/// and whose state adds one body, where the state directly after
/// the feature holds each of these bodies and the latest stored state before
/// it holds none. Any other feature stays native and keeps its losses.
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
        if assumed {
            losses.push(F3dLossCode::FeatureBaseFeatureStateBodyAssumed.note(format!(
                "feature {id}: no body-map pair names the body entity suffix; the one body that the state after the feature adds is read as its result (DR-4190)"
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
    /// No body-map pair names the body.
    assumed: bool,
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
        let selected = suffixes
            .iter()
            .map(|suffix| pairs.get(&(stream.clone(), *suffix)))
            .collect::<Vec<_>>();
        let assumed = matches!(selected.as_slice(), [None]);
        let bodies = if assumed {
            inserted_body(states, at).map(|body| vec![body])
        } else {
            selected
                .into_iter()
                .map(|body| body.cloned().flatten())
                .collect::<Option<Vec<_>>>()
        };
        let Some(bodies) = bodies else {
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

pub(super) fn suffix_option() -> CodecName {
    cadmpeg_ir::codec_name!("f3d:body_entity_suffixes")
}

/// The body entity suffixes of a native Base Feature.
fn suffixes(operation: &FeatureOperation) -> Option<Vec<u64>> {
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
    if states.held_after(at, bodies) != bodies.len() {
        return false;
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
            if bodies.iter().any(|body| state.contains(body.as_str())) {
                return false;
            }
        }
        return true;
    }
    true
}

/// The one body that the state directly after the member at `at` holds and
/// the latest stated state before it does not: the result of a Base Feature
/// with one body entity suffix that no body-map pair names.
fn inserted_body(states: &mut ScopeBodies<'_, '_>, at: usize) -> Option<BodyId> {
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
    let mut inserted = inserted.into_iter();
    let only = inserted.next().filter(|_| inserted.next().is_none())?;
    BodyId::mint(only.to_owned()).ok()
}

/// The bodies of the stored states of a scope.
pub(in crate::design_v11) struct ScopeBodies<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    scope: &'a Scope,
    /// The evaluations with content of the state after each feature.
    evaluations: BTreeMap<&'a FeatureId, Vec<usize>>,
    bodies: StateBodies<'a>,
}

impl<'a, 'c> ScopeBodies<'a, 'c> {
    pub(in crate::design_v11) fn new(
        ctx: &'a DecodeContext<'c>,
        ir: &'a CadIr,
        scope: &'a Scope,
    ) -> Self {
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

    /// The number of `bodies` that every stored state directly after the member
    /// at `at` holds.
    pub(in crate::design_v11) fn held_after(
        &mut self,
        at: usize,
        bodies: &BTreeSet<&BodyId>,
    ) -> usize {
        let after = self.after_indices(at);
        if after.is_empty() {
            return 0;
        }
        let mut held = bodies.clone();
        for evaluation in after {
            let Some(state) = self.resolve(evaluation) else {
                return 0;
            };
            held.retain(|body| state.contains(body.as_str()));
        }
        held.len()
    }

    fn resolve(&mut self, index: usize) -> Option<&HashSet<&'a str, FastBuildHasher>> {
        self.bodies.at(index, &self.ctx.policy().limits).ok()
    }
}

#[cfg(test)]
pub(in crate::design_v11) mod tests;

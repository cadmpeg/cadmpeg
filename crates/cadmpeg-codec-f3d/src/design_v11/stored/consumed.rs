// SPDX-License-Identifier: Apache-2.0
//! Base Features whose bodies a later timeline item consumes (§5.10).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::state_view::{EvaluationResolver, ResolvedState};
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::BodyId;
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
        let states = states.get_or_insert_with(|| States::new(ctx, ir, scope));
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
fn contributes(states: &mut States<'_, '_>, at: usize, bodies: &BTreeSet<&BodyId>) -> bool {
    let held = |state: &ResolvedState| {
        state
            .records()
            .bodies
            .iter()
            .filter(|body| bodies.contains(&body.id))
            .count()
    };
    let Some(after) = states.after(at) else {
        return false;
    };
    if after.is_empty() || after.iter().any(|state| held(state) != bodies.len()) {
        return false;
    }
    for before in (0..at).rev() {
        match states.after(before) {
            None => return false,
            Some(states) if states.is_empty() => {}
            Some(states) => return states.iter().all(|state| held(state) == 0),
        }
    }
    true
}

/// The one body that the state directly after the member at `at` holds and
/// the latest stated state before it does not: the result of a Base Feature
/// with one body entity suffix that no body-map pair names.
fn inserted_body(states: &mut States<'_, '_>, at: usize) -> Option<BodyId> {
    let held = |state: &ResolvedState| {
        state
            .records()
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<BTreeSet<_>>()
    };
    let after = states.after(at)?;
    let [after] = after.as_slice() else {
        return None;
    };
    let mut inserted = held(after);
    for before in (0..at).rev() {
        let earlier = states.after(before)?;
        if let [state] = earlier.as_slice() {
            for body in held(state) {
                inserted.remove(&body);
            }
            break;
        }
        if !earlier.is_empty() {
            return None;
        }
    }
    let mut inserted = inserted.into_iter();
    inserted.next().filter(|_| inserted.next().is_none())
}

/// The stored states of a scope, resolved by one session that shares their
/// chain.
struct States<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    scope: &'a Scope,
    /// The evaluations with content of the state after each feature.
    evaluations: BTreeMap<&'a FeatureId, Vec<&'a EvaluationId>>,
    resolver: EvaluationResolver<'a>,
}

impl<'a, 'c> States<'a, 'c> {
    fn new(ctx: &'a DecodeContext<'c>, ir: &'a CadIr, scope: &'a Scope) -> Self {
        let mut evaluations = BTreeMap::<_, Vec<_>>::new();
        for evaluation in &ir.design.evaluations {
            if evaluation.scope != scope.definition || evaluation.content.is_none() {
                continue;
            }
            if let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of {
                evaluations.entry(feature).or_default().push(&evaluation.id);
            }
        }
        Self {
            ctx,
            scope,
            evaluations,
            resolver: ir.evaluation_resolver(),
        }
    }

    /// The stored states after the member at `at`, or `None` where one of
    /// them does not resolve.
    fn after(&mut self, at: usize) -> Option<Vec<ResolvedState>> {
        let Member::Feature(feature) = &self.scope.members[at] else {
            return Some(Vec::new());
        };
        let limits = &self.ctx.policy().limits;
        let mut resolved = Vec::new();
        for id in self.evaluations.get(feature).into_iter().flatten() {
            resolved.push(self.resolver.resolve(id, limits).ok()?);
        }
        Some(resolved)
    }
}

#[cfg(test)]
mod tests;

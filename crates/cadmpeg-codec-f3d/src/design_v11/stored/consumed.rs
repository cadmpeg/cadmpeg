// SPDX-License-Identifier: Apache-2.0
//! Base Features whose bodies a later timeline item consumes (§5.10).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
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
    let mut found = Vec::new();
    for (at, member) in scope.members.iter().enumerate() {
        let Member::Feature(id) = member else {
            continue;
        };
        let Some((stream, _)) = scope.items.get(id) else {
            continue;
        };
        let Some(index) = ir
            .design
            .features
            .iter()
            .position(|feature| &feature.id == id)
        else {
            continue;
        };
        let Some(suffixes) = suffixes(&ir.design.features[index].definition.operation) else {
            continue;
        };
        let selected = suffixes
            .iter()
            .map(|suffix| pairs.get(&(stream.clone(), *suffix)))
            .collect::<Vec<_>>();
        let assumed = matches!(selected.as_slice(), [None]);
        let bodies = match selected.as_slice() {
            [None] => inserted_body(ctx, ir, scope, at).map(|body| vec![body]),
            _ => selected
                .into_iter()
                .map(|body| body.cloned().flatten())
                .collect::<Option<Vec<_>>>(),
        };
        let Some(bodies) = bodies else {
            continue;
        };
        let distinct = bodies.iter().collect::<BTreeSet<_>>();
        if bodies.is_empty() || distinct.len() != bodies.len() {
            continue;
        }
        ctx.charge_entities(1, "state F3D consumed Base Feature bodies")?;
        if contributes(ctx, ir, scope, at, &distinct) {
            found.push((index, id.clone(), bodies, assumed));
        }
    }
    for (index, id, bodies, assumed) in found {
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
fn contributes(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope,
    at: usize,
    bodies: &BTreeSet<&BodyId>,
) -> bool {
    let held = |state: &ResolvedState| {
        state
            .records()
            .bodies
            .iter()
            .filter(|body| bodies.contains(&body.id))
            .count()
    };
    let Some(after) = states(ctx, ir, scope, at) else {
        return false;
    };
    if after.is_empty() || after.iter().any(|state| held(state) != bodies.len()) {
        return false;
    }
    for before in (0..at).rev() {
        match states(ctx, ir, scope, before) {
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
fn inserted_body(ctx: &DecodeContext<'_>, ir: &CadIr, scope: &Scope, at: usize) -> Option<BodyId> {
    let held = |state: &ResolvedState| {
        state
            .records()
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<BTreeSet<_>>()
    };
    let after = states(ctx, ir, scope, at)?;
    let [after] = after.as_slice() else {
        return None;
    };
    let mut inserted = held(after);
    for before in (0..at).rev() {
        let states = states(ctx, ir, scope, before)?;
        if let [state] = states.as_slice() {
            for body in held(state) {
                inserted.remove(&body);
            }
            break;
        }
        if !states.is_empty() {
            return None;
        }
    }
    let mut inserted = inserted.into_iter();
    inserted.next().filter(|_| inserted.next().is_none())
}

/// The stored states after the member at `at`, or `None` where one of them
/// does not resolve.
fn states(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope,
    at: usize,
) -> Option<Vec<ResolvedState>> {
    let of = Evaluated::State(Position::After(scope.members[at].clone()));
    ir.design
        .evaluations
        .iter()
        .filter(|evaluation| {
            evaluation.scope == scope.definition
                && evaluation.of == of
                && evaluation.content.is_some()
        })
        .map(|evaluation| {
            ir.resolved_evaluation_state(&evaluation.id, &ctx.policy().limits)
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests;

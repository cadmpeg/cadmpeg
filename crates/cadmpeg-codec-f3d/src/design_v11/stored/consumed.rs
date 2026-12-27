// SPDX-License-Identifier: Apache-2.0
//! Stored features whose bodies the states give: Base Features whose bodies a
//! later timeline item consumes, and derives whose scopes store the bodies (§5.10).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::queries::state_view::StateBodies;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, Exactness};

use super::super::exactness::{Mark, MarkOwner};
use super::super::state_picks::refresh_native_loss;
use super::super::states::Scope;
use super::UNREAD_BODIES;
use crate::loss::F3dLossCode;

pub(in crate::design_v11) type PairBodies = BTreeMap<(String, u64), Option<BodyId>>;

/// The operand that the link of a derive of components leaves unread until the
/// states give the bodies.
pub(in crate::design_v11) const UNREAD_RESULTS: &str =
    "the bodies of the derived base scopes that name the derive record";

#[derive(Default)]
pub(crate) struct Restated(BTreeMap<FeatureId, BTreeSet<String>>);

impl Restated {
    pub(crate) fn note(
        &self,
        losses: &mut Vec<LossNote>,
        incomplete: &mut BTreeSet<FeatureId>,
        cleared: &mut BTreeSet<FeatureId>,
    ) {
        for (id, remaining) in &self.0 {
            refresh_native_loss(losses, id, remaining);
            if !state_bodies(losses, id) {
                incomplete.remove(id);
            }
            if remaining.is_empty() {
                cleared.insert(id.clone());
            }
        }
    }
}

/// Take the bodies out of the operands that the losses of `id` name as omitted,
/// and return whether they name another one.
fn state_bodies(losses: &mut Vec<LossNote>, id: &FeatureId) -> bool {
    let omitted = F3dLossCode::FeatureDesignOperandOmitted;
    let prefix = format!("feature {id}: the design operation does not state ");
    let mut others = false;
    losses.retain_mut(|loss| {
        let named = loss
            .message
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix('.'));
        let Some(named) = named.filter(|_| loss.code == omitted.kind()) else {
            return true;
        };
        let kept = named
            .split(", ")
            .filter(|operand| ![UNREAD_BODIES, UNREAD_RESULTS].contains(operand))
            .collect::<Vec<_>>()
            .join(", ");
        if kept.is_empty() {
            return false;
        }
        others = true;
        *loss = omitted.note(format!("{prefix}{kept}."));
        true
    });
    others
}

pub(in crate::design_v11) fn restate(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scope: &Scope,
    pairs: &PairBodies,
    marks: &mut Vec<Mark>,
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
        let (native_options, source_settings, origin) = match operation {
            FeatureOperation::Native {
                native_options,
                source_settings,
                ..
            } => (native_options, source_settings, StoredOrigin::Base {}),
            FeatureOperation::Stored {
                native_options,
                source_settings,
                origin,
                ..
            } => (native_options, source_settings, origin.clone()),
            _ => continue,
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
            origin,
            source_settings: std::mem::take(source_settings),
            native_options,
        };
        if let Some(suffixes) = unnamed(&assumed) {
            losses.push(F3dLossCode::FeatureBaseFeatureStateBodyAssumed.note(format!(
                "feature {id}: no body-map pair names {suffixes}; the state after the feature adds as many other bodies, which are read as its results (DR-4190)"
            )));
        }
        if matches!(
            operation,
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(_),
                ..
            }
        ) {
            marks.push(Mark {
                owner: MarkOwner::Feature(id.clone()),
                field: "value.bodies".to_owned(),
                exactness: Exactness::Inferred,
            });
        }
        restated.0.insert(id, remaining);
    }
    Ok(restated)
}

struct Found {
    index: usize,
    id: FeatureId,
    bodies: Vec<BodyId>,
    assumed: BTreeSet<u64>,
}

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

pub(in crate::design_v11) fn suffix_option() -> CodecName {
    cadmpeg_ir::codec_name!("f3d:body_entity_suffixes")
}

pub(in crate::design_v11) fn suffix_list(
    suffixes: impl IntoIterator<Item = u64>,
) -> Option<NativeOption> {
    suffixes
        .into_iter()
        .map(|suffix| {
            i64::try_from(suffix).map_or_else(
                |_| {
                    NonBlankString::new(suffix.to_string())
                        .map(|value| NativeOption::Text(Dimension::Literal(value)))
                },
                |value| Some(NativeOption::Integer(Dimension::Literal(value))),
            )
        })
        .collect::<Option<Vec<_>>>()
        .map(NativeOption::List)
}

pub(in crate::design_v11) fn suffixes(operation: &FeatureOperation) -> Option<Vec<u64>> {
    let (FeatureOperation::Native { native_options, .. }
    | FeatureOperation::Stored { native_options, .. }) = operation
    else {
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

pub(in crate::design_v11) struct ScopeBodies<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    scope: &'a Scope,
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
            if let Some(feature) = evaluation.of.state().and_then(Position::feature) {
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
mod tests;

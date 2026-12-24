// SPDX-License-Identifier: Apache-2.0
//! The order of the parameters of one owner.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};

use super::Parameter;
use crate::ids::document_prefix;

/// Local work cap for ordering the parameters of one owner scope.
///
/// Each ordering round scans every unresolved parameter and its dependencies,
/// so a dependency chain makes the ordering quadratic in the scope's
/// parameter count.
pub(super) const PARAMETER_ORDER_WORK: usize = 1 << 22;

/// Order the parameters of every owner of every document, and return how many
/// owners exceeded [`PARAMETER_ORDER_WORK`].
pub(super) fn normalize_parameter_ordinals(
    parameters: &mut [Parameter],
) -> Result<usize, CodecError> {
    let owners = parameters
        .iter()
        .map(|parameter| (parameter.id.clone(), parameter.owner.feature().cloned()))
        .collect::<HashMap<_, _>>();
    let mut groups = HashMap::<(String, Option<FeatureId>), Vec<usize>>::new();
    for (index, parameter) in parameters.iter().enumerate() {
        let document = document_prefix(&parameter.record).to_owned();
        groups
            .entry((document, parameter.owner.feature().cloned()))
            .or_default()
            .push(index);
    }
    let mut unordered = 0;
    for ((_, owner), indices) in groups {
        if !order_parameter_scope(
            parameters,
            &owners,
            owner.as_ref(),
            &indices,
            &cadmpeg_core::decode::WorkBudget::new(PARAMETER_ORDER_WORK),
        )? {
            unordered += 1;
        }
    }
    Ok(unordered)
}

/// Reassign the ordinals of one owner scope so each parameter follows its
/// same-scope dependencies, breaking cycles at their lowest-ordinal member.
///
/// Returns `false` when the ordering exhausts `budget`. The scope then keeps
/// its unique ordinal slots and loses its same-scope dependency edges, so the
/// projection stays valid. Decode reports the skipped scope as
/// `parameter.order-budget-exceeded` and the dropped edges as unbound
/// expression symbols.
fn order_parameter_scope(
    parameters: &mut [Parameter],
    owners: &HashMap<ParameterId, Option<FeatureId>>,
    owner: Option<&FeatureId>,
    indices: &[usize],
    budget: &cadmpeg_core::decode::WorkBudget,
) -> Result<bool, CodecError> {
    let mut source_order = indices.to_vec();
    source_order.sort_unstable_by(|a, b| {
        let a = &parameters[*a];
        let b = &parameters[*b];
        (a.ordinal, &a.id).cmp(&(b.ordinal, &b.id))
    });
    let mut ordinals = Vec::new();
    let mut previous: Option<u32> = None;
    for index in source_order {
        let parameter = &mut parameters[index];
        if let Some(previous) = previous {
            if parameter.ordinal <= previous {
                parameter.ordinal = previous
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("Design parameter ordinal exceeds u32"))?;
            }
        }
        ordinals.push(parameter.ordinal);
        previous = Some(parameter.ordinal);
    }
    let mut unresolved = HashSet::new();
    for index in indices {
        // discarded-value: each parameter index occurs once in its owner group.
        let _ = unresolved.insert(*index);
    }
    let mut resolved = HashSet::<ParameterId>::new();
    let mut order = Vec::new();
    while !unresolved.is_empty() {
        let mut ready = Vec::new();
        for index in &unresolved {
            let dependencies = &parameters[*index].dependencies;
            // The round charge also covers the component search of a
            // cycle-breaking round, which walks the same graph.
            if !budget.charge_by(1 + dependencies.len()) {
                break;
            }
            if dependencies.iter().all(|dependency| {
                owners.get(dependency).map(Option::as_ref) != Some(owner)
                    || resolved.contains(dependency)
            }) {
                ready.push(*index);
            }
        }
        if budget.exhausted() {
            for index in indices {
                parameters[*index]
                    .dependencies
                    .retain(|dependency| owners.get(dependency).map(Option::as_ref) != Some(owner));
            }
            return Ok(false);
        }
        ready.sort_by(|a, b| {
            let pa = &parameters[*a];
            let pb = &parameters[*b];
            pa.ordinal.cmp(&pb.ordinal).then_with(|| pa.id.cmp(&pb.id))
        });
        if ready.is_empty() {
            // Every blocked parameter has an unresolved dependency, so the
            // remaining graph contains a cycle. Break its lowest-ordinal
            // member, then resume ordering before selecting another cycle.
            let by_id = unresolved
                .iter()
                .map(|&index| (&parameters[index].id, index))
                .collect::<HashMap<_, _>>();
            let graph = unresolved.iter().map(|&index| {
                let needed = parameters[index].dependencies.iter();
                (index, needed.filter_map(|id| by_id.get(id).copied()))
            });
            let place = |index: usize| (parameters[index].ordinal, &parameters[index].id);
            let cycle = keyed_cycles(graph)
                .sets
                .into_iter()
                .filter_map(|set| {
                    Some((set.iter().copied().min_by_key(|&index| place(index))?, set))
                })
                .min_by_key(|(breaker, _)| place(*breaker));
            if let Some((breaker, set)) = cycle {
                let members = set
                    .into_iter()
                    .map(|index| parameters[index].id.clone())
                    .collect::<HashSet<_>>();
                parameters[breaker]
                    .dependencies
                    .retain(|dependency| !members.contains(dependency));
            }
            continue;
        }
        for index in ready {
            unresolved.remove(&index);
            let id = parameters[index].id.clone();
            // discarded-value: a parameter is resolved once.
            let _ = resolved.insert(id);
            order.push(index);
        }
    }
    for (index, ordinal) in order.into_iter().zip(ordinals) {
        parameters[index].ordinal = ordinal;
    }
    Ok(true)
}

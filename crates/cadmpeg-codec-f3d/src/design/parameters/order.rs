// SPDX-License-Identifier: Apache-2.0
//! The order of the parameters of one owner.

use std::collections::{HashMap, HashSet};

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
            let cycle = cyclic_parameter_components(parameters, &unresolved)
                .into_iter()
                .map(|(first, remaining)| {
                    let breaker = remaining.iter().copied().fold(first, |best, index| {
                        let candidate = &parameters[index];
                        let current = &parameters[best];
                        if (candidate.ordinal, &candidate.id) < (current.ordinal, &current.id) {
                            index
                        } else {
                            best
                        }
                    });
                    (breaker, first, remaining)
                })
                .min_by(|(a, _, _), (b, _, _)| {
                    let a = &parameters[*a];
                    let b = &parameters[*b];
                    (a.ordinal, &a.id).cmp(&(b.ordinal, &b.id))
                });
            if let Some((breaker, first, remaining)) = cycle {
                let mut members = HashSet::new();
                for index in std::iter::once(first).chain(remaining) {
                    let id = parameters[index].id.clone();
                    // discarded-value: component indices are distinct.
                    let _ = members.insert(id);
                }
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

/// Strongly connected components of the unresolved parameter graph that contain a cycle.
/// Each component retains one member separately from its remaining members.
fn cyclic_parameter_components(
    parameters: &[Parameter],
    unresolved: &HashSet<usize>,
) -> Vec<(usize, Vec<usize>)> {
    enum Visit {
        Enter(usize),
        Leave(usize),
    }

    let mut indices = Vec::new();
    for index in unresolved {
        indices.push(*index);
    }
    let mut local_by_id = HashMap::new();
    for (local, index) in indices.iter().enumerate() {
        // discarded-value: distinct parameter IDs retain one local index.
        let _ = local_by_id.insert(&parameters[*index].id, local);
    }
    let mut edges = Vec::new();
    for index in &indices {
        let mut dependencies = Vec::new();
        for dependency in &parameters[*index].dependencies {
            if let Some(local) = local_by_id.get(dependency) {
                dependencies.push(*local);
            }
        }
        edges.push(dependencies);
    }
    let mut incoming = Vec::new();
    for _ in &indices {
        incoming.push(Vec::new());
    }
    for (source, dependencies) in edges.iter().enumerate() {
        for &target in dependencies {
            incoming[target].push(source);
        }
    }

    // Iterative graph walks keep long source dependency chains off the call stack.
    let mut visited = HashSet::new();
    let mut finished = Vec::new();
    for root in 0..indices.len() {
        if visited.contains(&root) {
            continue;
        }
        let mut pending = Vec::new();
        pending.push(Visit::Enter(root));
        while let Some(visit) = pending.pop() {
            match visit {
                Visit::Enter(node) => {
                    if !visited.insert(node) {
                        continue;
                    }
                    pending.push(Visit::Leave(node));
                    for dependency in &edges[node] {
                        pending.push(Visit::Enter(*dependency));
                    }
                }
                Visit::Leave(node) => {
                    finished.push(node);
                }
            }
        }
    }

    let mut assigned = HashSet::new();
    let mut cycles = Vec::new();
    for root in finished.into_iter().rev() {
        if !assigned.insert(root) {
            continue;
        }
        let mut remaining_members = Vec::new();
        let mut pending = Vec::new();
        pending.push(root);
        while let Some(node) = pending.pop() {
            for &source in &incoming[node] {
                if assigned.insert(source) {
                    remaining_members.push(indices[source]);
                    pending.push(source);
                }
            }
        }
        if !remaining_members.is_empty() || edges[root].contains(&root) {
            cycles.push((indices[root], remaining_members));
        }
    }
    cycles
}

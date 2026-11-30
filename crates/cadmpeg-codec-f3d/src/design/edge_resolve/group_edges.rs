// SPDX-License-Identifier: Apache-2.0
//! The edges that an operand group selects in the state before its feature.

use super::{
    native_stream, resolved_edge_operand, DesignConstructionOperandGroup,
    DesignEdgeIdentityOperand, DesignEdgeOperand, DesignParameterScope,
};
use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::features::surface_inputs::SurfaceBoundary;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use std::collections::{BTreeSet, HashMap};

/// State the edges of each group that a feature of `features` selects.
pub(crate) fn bind(
    groups: &mut [DesignConstructionOperandGroup],
    features: &[Feature],
    scopes: &[DesignParameterScope],
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
) {
    let scopes = scopes
        .iter()
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    let mut selected = HashMap::new();
    for feature in features {
        let Some(scope) = feature
            .native_ref
            .as_deref()
            .and_then(|native| scopes.get(native))
        else {
            continue;
        };
        for selection in selections(feature) {
            let (state, edges, unresolved, native) = match selection {
                EdgeSelection::Historical {
                    state,
                    edges,
                    native,
                } => (state, edges.as_slice(), &[][..], native.as_str()),
                EdgeSelection::HistoricalPartial {
                    state,
                    edges,
                    unresolved,
                    native,
                } => (
                    state,
                    edges.as_slice(),
                    unresolved.as_slice(),
                    native.as_str(),
                ),
                _ => continue,
            };
            let state_id = scope
                .previous_history_state_id()
                .into_iter()
                .chain(
                    operands
                        .iter()
                        .filter_map(|operand| operand.recipe_state_id),
                )
                .find(|id| crate::ids::feature_input_topology_id(&feature.id, *id) == *state);
            let slots = edges
                .iter()
                .map(|edge| edge.as_str().rsplit(':').next()?.parse().ok())
                .collect::<Option<Vec<i64>>>();
            if let (Some(state_id), Some(slots)) = (state_id, slots) {
                selected.insert(native, (state_id, slots, unresolved));
            }
        }
    }
    for group in groups {
        if let Some((state_id, slots, unresolved)) = selected.remove(group.id.as_str()) {
            let members = members(group, operands, identities);
            group.selected = Some(DesignGroupSelection {
                entity: DesignGroupEntity::Edge,
                state_id,
                member_slots: member_slots(&members, &slots, unresolved),
                slots: if unresolved.is_empty() {
                    slots
                } else {
                    Vec::new()
                },
            });
        }
    }
}

fn selections(feature: &Feature) -> Vec<&EdgeSelection> {
    let (FeatureDefinition::Operation(operation)
    | FeatureDefinition::PostProcess { operation, .. }) = feature.evaluation.definition();
    match operation {
        FeatureOperation::Fillet { groups } => groups.iter().map(|group| &group.edges).collect(),
        FeatureOperation::Chamfer { groups, .. } => {
            groups.iter().map(|group| &group.edges).collect()
        }
        FeatureOperation::SheetMetalEdgeFlange(flange) => flange.edges.iter().collect(),
        FeatureOperation::SheetMetalHem { edges, .. }
        | FeatureOperation::FilledSurface {
            boundary: SurfaceBoundary::Edges(edges),
            ..
        } => vec![edges],
        _ => Vec::new(),
    }
}

/// The operand records of one member: the edge that they state alone, and
/// their ids.
struct Member<'a> {
    own: Option<i64>,
    ids: Vec<&'a str>,
}

fn members<'a>(
    group: &DesignConstructionOperandGroup,
    operands: &'a [DesignEdgeOperand],
    identities: &'a [DesignEdgeIdentityOperand],
) -> Vec<Member<'a>> {
    let stream = native_stream(&group.id);
    group
        .members()
        .iter()
        .map(|member| {
            let operand = operands.iter().find(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == member.value
            });
            let identity = identities.iter().find(|identity| {
                native_stream(&identity.id) == stream
                    && identity.scope_record_index == group.scope_record_index
                    && identity.group_record_index == group.record_index
                    && identity.record_index() == member.value
            });
            let stated = [
                operand.and_then(resolved_edge_operand),
                identity.and_then(|identity| identity.resolved_edge_slot),
            ];
            Member {
                own: match stated {
                    [Some(recipe), Some(identity)] if recipe != identity => None,
                    [recipe, identity] => recipe.or(identity),
                },
                ids: operand
                    .map(|operand| operand.id.as_str())
                    .into_iter()
                    .chain(identity.map(|identity| identity.id.as_str()))
                    .collect(),
            }
        })
        .collect()
}

/// The edge of each member. An edge that no member states alone belongs to the
/// member that is left, in member order, where a selection names the members
/// that it leaves out.
fn member_slots<T: AsRef<str>>(
    members: &[Member<'_>],
    slots: &[i64],
    unresolved: &[T],
) -> Vec<Option<i64>> {
    let mut held = members
        .iter()
        .map(|member| member.own.filter(|slot| slots.contains(slot)))
        .collect::<Vec<_>>();
    let taken = held.iter().copied().flatten().collect::<BTreeSet<_>>();
    let free = slots
        .iter()
        .copied()
        .filter(|slot| !taken.contains(slot))
        .collect::<Vec<_>>();
    let open = members
        .iter()
        .enumerate()
        .filter(|(index, member)| {
            held[*index].is_none()
                && !unresolved
                    .iter()
                    .any(|id| member.ids.contains(&id.as_ref()))
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let ordered = !unresolved.is_empty() || members.len() == 1;
    if ordered && open.len() == free.len() {
        for (index, slot) in open.into_iter().zip(free) {
            held[index] = Some(slot);
        }
    }
    held
}

#[cfg(test)]
mod tests;

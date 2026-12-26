// SPDX-License-Identifier: Apache-2.0
//! Complete unresolved treatment members from historical recipe boundaries.

use crate::design::edge_resolve::group_edges::{GroupEdges, Treatment};
use crate::design::edge_resolve::{reads_edge_recipe, resolved_edge_operand};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::topology::{
    construction::DesignConstructionOperandGroup,
    edge_identity::{DesignEdgeIdentityOperand, DesignEdgeOperand},
    historical_context::AsmFaceBoundary,
};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

pub(crate) fn apply(
    treatments: &mut [Treatment<'_>],
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
    boundaries: &[AsmFaceBoundary],
    losses: &mut Vec<LossNote>,
) {
    let boundaries = boundaries.iter().map(|b| (b.id.as_str(), b)).collect();
    for set in treatments
        .iter_mut()
        .flat_map(|treatment| &mut treatment.sets)
    {
        if let Some(group) = set.group {
            apply_group(
                &mut set.edges,
                group,
                operands,
                identities,
                &boundaries,
                losses,
            );
        }
    }
}

pub(crate) fn apply_group(
    edges: &mut GroupEdges,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
    boundaries: &HashMap<&str, &AsmFaceBoundary>,
    losses: &mut Vec<LossNote>,
) {
    let open = match edges {
        GroupEdges::Unread => true,
        GroupEdges::State { unresolved, .. } => !unresolved.is_empty(),
        GroupEdges::Unresolved | GroupEdges::Current(_) => false,
    };
    if !open || !group.lost_edge_references.is_empty() {
        return;
    }
    let Some((state_id, members)) = group_members(group, operands) else {
        return;
    };
    let (mut slots, mut unresolved, mut inferred) = match edges {
        GroupEdges::State {
            state_id: stated,
            slots,
            unresolved,
            inferred,
        } if *stated == state_id => (slots.clone(), unresolved.clone(), *inferred),
        GroupEdges::Unread => (
            Vec::new(),
            members.iter().map(|o| o.id.clone()).collect::<Vec<_>>(),
            false,
        ),
        _ => return,
    };
    let mut notes = Vec::new();
    let mut selected = false;
    for operand in members {
        if !unresolved.contains(&operand.id) || resolved_edge_operand(operand).is_some() {
            continue;
        }
        let Some(edge) = crate::history::fragment_edge::context_edge(operand, boundaries) else {
            continue;
        };
        if (edge.inferred || !operand.transition_deleted_edge_slots.contains(&edge.slot))
            && identities.iter().any(|identity| {
                native_stream(&identity.id) == native_stream(&group.id)
                    && identity.scope_record_index == group.scope_record_index
                    && identity.group_record_index == group.record_index
                    && identity.record_index() == operand.record_index()
                    && (identity.resolved_edge_slot.is_some()
                        || !identity.resolved_edge_slots.is_empty())
            })
        {
            continue;
        }
        if !slots.contains(&edge.slot) {
            slots.push(edge.slot);
        }
        unresolved.retain(|id| id != &operand.id);
        if edge.inferred {
            notes.push(
                crate::history::edge_operand_history::inferred_edge_selection_note(
                    &operand.id,
                    state_id,
                    edge.slot,
                ),
            );
        }
        inferred |= edge.inferred;
        selected = true;
    }
    if selected {
        *edges = GroupEdges::State {
            state_id,
            slots,
            unresolved,
            inferred,
        };
        losses.extend(notes);
    }
}

fn group_members<'a>(
    group: &DesignConstructionOperandGroup,
    operands: &'a [DesignEdgeOperand],
) -> Option<(i64, Vec<&'a DesignEdgeOperand>)> {
    let mut members = Vec::new();
    for member in group.members() {
        let mut matches = operands.iter().filter(|o| {
            native_stream(&o.id) == native_stream(&group.id)
                && o.scope_record_index == group.scope_record_index
                && o.record_index() == member.value
        });
        let operand = matches.next().filter(|_| matches.next().is_none())?;
        if !reads_edge_recipe(operand)
            || members
                .iter()
                .any(|o: &&DesignEdgeOperand| o.id == operand.id)
        {
            return None;
        }
        members.push(operand);
    }
    let state_id = members.first().and_then(|o| o.recipe_state_id)?;
    if members.iter().any(|o| o.recipe_state_id != Some(state_id)) {
        return None;
    }
    Some((state_id, members))
}

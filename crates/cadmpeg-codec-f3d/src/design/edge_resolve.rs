// SPDX-License-Identifier: Apache-2.0
//! Resolve edge-selection operands to stable edge identities.

use crate::ids::{self, native_stream};
use crate::records::{
    feature::{scope::DesignParameterScope, work_geometry::DesignEdgeTreatmentVertexOperand},
    topology::{
        construction::DesignConstructionOperandGroup, edge_identity::DesignEdgeIdentityOperand,
        edge_identity::DesignEdgeOperand,
    },
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) mod group_edges;
mod surface_patch;
use group_edges::GroupEdges;
use surface_patch::{surface_patch_grouped_recipe_edges, SurfacePatchRecipeEdges};

const EPS_EDGE_RESOLVE_RADIUS_EDGE_GROUP_CANDIDATES_E9: f64 = 1.0e-9;
const EPS_EDGE_RESOLVE_RADIUS_EDGE_IDENTITY_GROUP_CANDIDATES_E9: f64 = 1.0e-9;

fn sorted_transition_slots(slots: &[i64]) -> Vec<i64> {
    let mut sorted = slots.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
}

pub(in crate::design) fn edge_group(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    ctx: &DecodeContext<'_>,
) -> Result<GroupEdges, CodecError> {
    edge_group_with_transition_chain(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        (
            EdgeGroupProof::Generic,
            None,
            &mut EdgeGroupAssumptions::default(),
            None,
        ),
        ctx,
    )
}

/// Resolve a grouped patch boundary through the serialized recipe roles.
fn surface_patch_edges(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    face_boundaries: &[crate::records::topology::historical_context::AsmFaceBoundary],
    previous_state_id: Option<i64>,
    ctx: &DecodeContext<'_>,
) -> Result<GroupEdges, CodecError> {
    let fallback = || {
        edge_group(
            group,
            groups,
            operands,
            identity_operands,
            previous_state_id,
            ctx,
        )
    };
    let stream = native_stream(&group.id);
    let mut member_ids = HashSet::new();
    for member in group.members() {
        if !member_ids.insert(member.value) {
            return Ok(GroupEdges::Unread);
        }
    }
    let mut matched_operands = Vec::new();
    for member in group.members() {
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == member.value
        });
        let Some(operand) = matches.next() else {
            return Ok(GroupEdges::Unread);
        };
        if matches.next().is_some() {
            return Ok(GroupEdges::Unread);
        }
        matched_operands.push(operand);
    }
    let edges = match surface_patch_grouped_recipe_edges(&matched_operands, face_boundaries) {
        SurfacePatchRecipeEdges::Absent => return fallback(),
        SurfacePatchRecipeEdges::Inconclusive => {
            return Ok(GroupEdges::Unread);
        }
        SurfacePatchRecipeEdges::Resolved(edges) => edges,
    };
    if previous_state_id.is_some_and(|state| {
        matched_operands.iter().any(|operand| {
            operand
                .recipe_state_id
                .is_some_and(|candidate| candidate != state)
        })
    }) {
        return Ok(GroupEdges::Unread);
    }
    let state_id = previous_state_id.or_else(|| {
        let mut states = matched_operands
            .iter()
            .filter_map(|operand| operand.recipe_state_id);
        let state_id = states.next()?;
        (states.all(|candidate| candidate == state_id)
            && matched_operands
                .iter()
                .all(|operand| operand.recipe_state_id == Some(state_id)))
        .then_some(state_id)
    });
    let Some(state_id) = state_id else {
        return Ok(GroupEdges::Current(edges));
    };
    let mut edge_slots = Vec::new();
    for edge in &edges {
        let Some(slot) = stable_edge_slot(edge) else {
            return fallback();
        };
        edge_slots.push(slot);
    }
    Ok(GroupEdges::state(state_id, edge_slots))
}

fn stable_edge_slot(edge: &cadmpeg_ir::ids::EdgeId) -> Option<i64> {
    edge.as_str()
        .rsplit_once('#')?
        .1
        .split(':')
        .next()?
        .parse::<i64>()
        .ok()
}

/// Resolve an `EdgeFlange` group from the evidence of its members, else from
/// its updated source edges. A member that neither settles stays unresolved
/// beside the edges of the others.
fn edge_flange_edges(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<GroupEdges, CodecError> {
    let selection = edge_group(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        ctx,
    )?;
    let updated =
        edge_flange_updated_edges(group, operands, &selection, previous_state_id, ctx, losses)?;
    match updated {
        Some(updated) => Ok(updated),
        None => name_unsettled_members(group, operands, identity_operands, selection, ctx),
    }
}

/// Resolve a selectorless `EdgeFlange` group from its updated source edges.
///
/// An `EdgeFlange` operation preserves the selected source edge as an updated
/// edge. This fallback is admitted only when no member carries names that a zero
/// discriminator closes, and each member whose names select no edge has exactly
/// one such edge and carries no selector evidence. A member whose discriminated
/// names select an edge keeps it, also beside a member without names. A
/// multi-edge update therefore remains native instead of assigning every
/// changed boundary edge to the group. An updated edge beside names that select
/// none is an assumption, which a loss states for each such member.
fn edge_flange_updated_edges(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignEdgeOperand],
    selection: &GroupEdges,
    previous_state_id: Option<i64>,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<GroupEdges>, CodecError> {
    // The edges that the names select for fewer than all members.
    let named: &[i64] = match selection {
        GroupEdges::Unread => &[],
        GroupEdges::State {
            slots, unresolved, ..
        } if !unresolved.is_empty() || slots.len() < group.members().len() => slots,
        _ => return Ok(None),
    };
    let Some(previous_state_id) = previous_state_id else {
        return Ok(None);
    };
    let mut record_indices = HashSet::new();
    let mut members = Vec::new();
    for member in group.members() {
        if !record_indices.insert(member.value) {
            return Ok(None);
        }
        let Some(operand) = sole_group_operand(group, member.value, operands) else {
            return Ok(None);
        };
        members.push(operand);
    }
    let mut candidate_sets = Vec::new();
    let mut assumed = Vec::new();
    for (operand, selected) in members
        .iter()
        .zip(named_member_edges(&members, named, ctx)?)
    {
        let discriminated =
            crate::records::dimensions::stores_discriminator(&operand.recipe_references);
        let edge = match selected {
            Some(edge) if discriminated => edge,
            _ => {
                let Some(edge) = edge_flange_updated_edge_candidate(operand, discriminated) else {
                    return Ok(None);
                };
                if discriminated {
                    assumed.push((operand, edge));
                }
                edge
            }
        };
        candidate_sets.push(vec![edge]);
    }
    let Some(edges) = unique_bipartite_assignment(&candidate_sets, ctx)? else {
        return Ok(None);
    };
    if edges.is_empty() || named.iter().any(|edge| !edges.contains(edge)) {
        return Ok(None);
    }
    let updated = GroupEdges::state(previous_state_id, edges);
    if assumed.is_empty() {
        return Ok(Some(updated));
    }
    for (operand, edge) in assumed {
        let names = if named_faces_miss_edge(operand, edge) {
            "the names of its recipe select no edge, and no face that they join bounds this edge"
        } else {
            "the names of its recipe select no edge"
        };
        let note = crate::loss::F3dLossCode::HistoricalEdgeSelectionUpdatedEdgeAssumed.note(format!(
            "Operand {} is read with the assumption that the one boundary edge that the flange updates is the selected edge; {names}.",
            operand.id
        ));
        if !losses.contains(&note) {
            losses.push(note);
        }
    }
    Ok(Some(updated.assumed()))
}

/// By member, the edge that its names select, alone or in the one assignment of
/// the group to the edges `named`.
fn named_member_edges(
    members: &[&DesignEdgeOperand],
    named: &[i64],
    ctx: &DecodeContext<'_>,
) -> Result<Vec<Option<i64>>, CodecError> {
    let mut edges = members
        .iter()
        .map(|operand| resolved_edge_operand(operand))
        .collect::<Vec<_>>();
    let assigned = unique_edge_group_assignment(members, ctx)?;
    let Some(assigned) = assigned.filter(|assigned| assigned.as_slice() == named) else {
        return Ok(edges);
    };
    let mut assigned = assigned.into_iter();
    for (operand, edge) in members.iter().zip(&mut edges) {
        if edge.is_some() || !contributes_context_only(operand) {
            *edge = assigned.next();
        }
    }
    Ok(edges)
}

/// Whether the recipe of `operand` holds no proof that assigns it an edge.
fn contributes_context_only(operand: &DesignEdgeOperand) -> bool {
    edge_group_assignment_candidates(
        &operand.recipe_selectors,
        edge_operand_reference_edge_sets(operand),
    ) == Some(EdgeAssignmentCandidates::Context)
}

/// The one edge operand of the scope of `group` at the record `member`.
fn sole_group_operand<'a>(
    group: &DesignConstructionOperandGroup,
    member: u32,
    operands: &'a [DesignEdgeOperand],
) -> Option<&'a DesignEdgeOperand> {
    let stream = native_stream(&group.id);
    let mut matching = operands.iter().filter(|operand| {
        native_stream(&operand.id) == stream
            && operand.scope_record_index == group.scope_record_index
            && operand.record_index() == member
    });
    let operand = matching.next()?;
    matching.next().is_none().then_some(operand)
}

/// Name the members that contribute no edge to a `selection` with fewer edges
/// than members. Members that share one edge all contribute it. A set that is
/// neither the assignment of the member evidence nor made of edges that members
/// state alone shows no member for its edges, and stays as it is.
fn name_unsettled_members(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    mut selection: GroupEdges,
    ctx: &DecodeContext<'_>,
) -> Result<GroupEdges, CodecError> {
    let GroupEdges::State {
        slots, unresolved, ..
    } = &mut selection
    else {
        return Ok(selection);
    };
    if !unresolved.is_empty() || slots.len() >= group.members().len() {
        return Ok(selection);
    }
    let Some(members) = group
        .members()
        .iter()
        .map(|member| sole_group_operand(group, member.value, operands))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(selection);
    };
    let assigned = unique_edge_group_assignment(&members, ctx)?
        .is_some_and(|edges| edges.as_slice() == slots.as_slice());
    let stream = native_stream(&group.id);
    let identities = |record_index: u32| {
        identity_operands.iter().filter(move |identity| {
            native_stream(&identity.id) == stream
                && identity.scope_record_index == group.scope_record_index
                && identity.group_record_index == group.record_index
                && identity.record_index() == record_index
        })
    };
    if !assigned {
        let own = members
            .iter()
            .flat_map(|operand| {
                resolved_edge_operand(operand).into_iter().chain(
                    identities(operand.record_index())
                        .filter_map(|identity| identity.resolved_edge_slot),
                )
            })
            .collect::<HashSet<_>>();
        if !slots.iter().all(|slot| own.contains(slot)) {
            return Ok(selection);
        }
    }
    for operand in members {
        let identified = identities(operand.record_index()).any(|identity| {
            identity.resolved_edge_slot.is_some() || !identity.resolved_edge_slots.is_empty()
        });
        if identified || resolved_edge_operand(operand).is_some() {
            continue;
        }
        let context = if assigned {
            contributes_context_only(operand)
        } else {
            operand.changed_boundary_edge_slots.is_empty()
        };
        if context {
            unresolved.push(operand.id.clone());
        }
    }
    Ok(selection)
}

/// The one updated boundary edge of an `EdgeFlange` member whose names select no
/// edge. Names admit it where they are `discriminated`.
fn edge_flange_updated_edge_candidate(
    operand: &DesignEdgeOperand,
    discriminated: bool,
) -> Option<i64> {
    if !discriminated
        && (!operand.recipe_references.is_empty()
            || !operand.recipe_reference_contexts.is_empty()
            || operand.local_topology_references.is_some())
    {
        return None;
    }
    if !operand.recipe_selectors.is_empty() {
        return None;
    }
    let [edge] = operand.updated_boundary_edge_slots.as_slice() else {
        return None;
    };
    if !operand.preceding_boundary_edge_slots.contains(edge)
        || !operand.changed_boundary_edge_slots.contains(edge)
        || operand.deleted_boundary_edge_slots.contains(edge)
        || !operand.result_boundary_edge_slots.contains(edge)
    {
        return None;
    }
    Some(*edge)
}

/// Whether the names of `operand` join faces and none of these faces bounds
/// `edge`.
fn named_faces_miss_edge(operand: &DesignEdgeOperand, edge: i64) -> bool {
    let mut contexts = operand
        .recipe_reference_contexts
        .iter()
        .filter(|context| !context.preceding_faces.is_empty())
        .peekable();
    contexts.peek().is_some()
        && !contexts.any(|context| context.changed_reference_edge_slots.contains(&edge))
}

#[derive(Clone, Copy)]
pub(crate) struct EdgeTreatmentInputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) operands: &'a [DesignEdgeOperand],
    pub(crate) identity_operands: &'a [DesignEdgeIdentityOperand],
    pub(crate) vertex_operands: &'a [DesignEdgeTreatmentVertexOperand],
    pub(crate) histories: &'a [crate::history_records::AsmHistory],
    pub(crate) previous_state_id: Option<i64>,
    pub(crate) treatment_radius: Option<f64>,
}

/// Resolve an edge-treatment group. With `shared_transition`, the group's
/// transition proofs and one-member radius-candidate proof are withheld when
/// an identity of another group in the scope carries the group's transition
/// edge set, and the flag records that they were withheld.
fn treatment_group(
    group: &DesignConstructionOperandGroup,
    input: EdgeTreatmentInputs<'_>,
    shared_transition: Option<&mut bool>,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<GroupEdges, CodecError> {
    let mut assumptions = EdgeGroupAssumptions::default();
    let mut selection =
        treatment_group_with_corners(group, input, ctx, (&mut assumptions, shared_transition))?;
    let complete = selection.complete().is_some();
    selection = mark_side_neighbor_selection(group, input.operands, selection, losses);
    if complete && (assumptions.deleted_set || assumptions.first_side_pair) {
        selection = selection.assumed();
    }
    if complete && assumptions.deleted_set {
        losses.push(crate::loss::F3dLossCode::HistoricalEdgeSelectionDeletedSetAssumed.note(format!(
            "Group {} is read with the assumption that the treated edge set equals the transition-deleted set.",
            group.id
        )));
    }
    if complete && assumptions.first_side_pair {
        losses.push(crate::loss::F3dLossCode::HistoricalEdgeSelectionFirstSidePairAssumed.note(format!(
            "Group {} is read with the assumption that each member whose first side names two or three faces selects an edge that two of those faces share, and that the members select distinct edges.",
            group.id
        )));
    }
    Ok(selection)
}

fn mark_side_neighbor_selection(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignEdgeOperand],
    mut selection: GroupEdges,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> GroupEdges {
    for operand in operands {
        if operand.scope_record_index == group.scope_record_index
            && native_stream(&operand.id) == native_stream(&group.id)
            && group
                .members()
                .iter()
                .any(|member| member.value == operand.record_index())
            && side_neighbor_assumed(operand)
            && matches!(&selection, GroupEdges::State { slots, .. }
                if resolved_edge_operand(operand).is_some_and(|slot| slots.contains(&slot)))
        {
            selection = selection.assumed();
            note_side_neighbor_assumption(operand, losses);
        }
    }
    selection
}

fn treatment_group_with_corners(
    group: &DesignConstructionOperandGroup,
    input: EdgeTreatmentInputs<'_>,
    ctx: &DecodeContext<'_>,
    (assumptions, shared_transition): (&mut EdgeGroupAssumptions, Option<&mut bool>),
) -> Result<GroupEdges, CodecError> {
    let EdgeTreatmentInputs {
        groups,
        operands,
        identity_operands,
        vertex_operands,
        histories,
        previous_state_id,
        treatment_radius,
        ..
    } = input;

    let stream = native_stream(&group.id);
    let has_group_corner = vertex_operands.iter().any(|operand| {
        native_stream(&operand.id) == stream
            && operand.scope_record_index == group.scope_record_index
            && operand.group_record_index == group.record_index
    });
    if !has_group_corner {
        return edge_group_with_transition_chain(
            group,
            groups,
            operands,
            identity_operands,
            previous_state_id,
            (
                EdgeGroupProof::Treatment {
                    radius: treatment_radius,
                },
                None,
                assumptions,
                shared_transition,
            ),
            ctx,
        );
    }
    let mut corner_slots = Vec::new();
    let mut edge_members = Vec::new();
    for (ordinal, member) in group.members().iter().copied().enumerate() {
        let edge_count = operands
            .iter()
            .filter(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == member.value
            })
            .count();
        let corner = u32::try_from(ordinal).ok().and_then(|ordinal| {
            let mut matches = vertex_operands.iter().filter(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.group_record_index == group.record_index
                    && operand.group_member_ordinal == ordinal
                    && operand.recipe.record_index() == member.value
            });
            let corner = matches.next()?;
            matches.next().is_none().then_some(corner)
        });
        match (edge_count, corner) {
            (1, None) => {
                edge_members.push(member);
            }
            (0, Some(corner)) => {
                let Some(resolution) = corner.recipe.resolution else {
                    return Ok(GroupEdges::Unread);
                };
                if Some(resolution.state_id) != previous_state_id {
                    return Ok(GroupEdges::Unread);
                }
                corner_slots.push(resolution.vertex_slot());
            }
            _ => return Ok(GroupEdges::Unread),
        }
    }
    if edge_members.is_empty() {
        return Ok(GroupEdges::Unread);
    }
    let selection = edge_group_with_transition_chain(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        (
            EdgeGroupProof::Treatment {
                radius: treatment_radius,
            },
            Some(&edge_members),
            assumptions,
            shared_transition,
        ),
        ctx,
    )?;
    if corner_slots.is_empty() {
        return Ok(selection);
    }
    let Some((_, slots)) = selection.complete() else {
        return Ok(GroupEdges::Unread);
    };
    let Some(state_id) = previous_state_id else {
        return Ok(GroupEdges::Unread);
    };
    let mut states = histories
        .iter()
        .filter(|history| ids::same_native_occurrence(&history.id, &group.id))
        .flat_map(|history| history.states().iter().map(move |state| (history, state)))
        .filter(|(_, state)| state.state_id == state_id);
    let Some((history, state)) = states.next() else {
        return Ok(GroupEdges::Unread);
    };
    let Some(topology) = history.topology(state) else {
        return Ok(GroupEdges::Unread);
    };
    if states.next().is_some() {
        return Ok(GroupEdges::Unread);
    }
    let mut endpoints = HashSet::new();
    for edge_slot in slots.iter().copied() {
        let mut matches = topology
            .edge_vertices
            .iter()
            .filter(|edge| edge.edge == edge_slot);
        let Some(edge) = matches.next() else {
            return Ok(GroupEdges::Unread);
        };
        if matches.next().is_some() {
            return Ok(GroupEdges::Unread);
        }
        endpoints.insert(edge.start_vertex);
        endpoints.insert(edge.end_vertex);
    }
    if corner_slots.iter().all(|corner| endpoints.contains(corner)) {
        Ok(selection)
    } else {
        Ok(GroupEdges::Unread)
    }
}

/// Readings that a resolved treatment group assumes.
#[derive(Default)]
struct EdgeGroupAssumptions {
    /// The treated edge set equals the transition-deleted set.
    deleted_set: bool,
    /// A member whose first side names three faces selects an edge that two
    /// of them share, and the members select distinct edges.
    first_side_pair: bool,
}

#[derive(Clone, Copy)]
enum EdgeGroupProof {
    /// Member-local recipe and persistent-identity proofs only.
    Generic,
    /// Fillet or Chamfer proofs that may consume an exact operation transition.
    Treatment { radius: Option<f64> },
}

fn edge_group_with_transition_chain(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    (proof, members_override, assumptions, shared_transition): (
        EdgeGroupProof,
        Option<&[crate::records::identity::Located<u32>]>,
        &mut EdgeGroupAssumptions,
        Option<&mut bool>,
    ),
    ctx: &DecodeContext<'_>,
) -> Result<GroupEdges, CodecError> {
    let members = members_override.unwrap_or_else(|| group.members());

    let (allow_edge_treatment_transition_chain, treatment_radius) = match proof {
        EdgeGroupProof::Generic => (false, None),
        EdgeGroupProof::Treatment { radius } => (true, radius),
    };

    let unmatched_selection = |state_id: Option<i64>| -> Result<GroupEdges, CodecError> {
        if group.lost_edge_references.is_empty() {
            Ok(GroupEdges::Unread)
        } else {
            let Some(state_id) = state_id else {
                return Ok(GroupEdges::Unresolved);
            };
            Ok(partial_edges(
                group
                    .lost_edge_references
                    .iter()
                    .map(|identity| (identity.as_str(), None)),
                state_id,
            )
            .unwrap_or(GroupEdges::Unresolved))
        }
    };
    let stream = native_stream(&group.id);
    let has_surface_patch_operand = operands.iter().any(|operand| {
        native_stream(&operand.id) == stream
            && operand.scope_record_index == group.scope_record_index
            && members
                .iter()
                .any(|member| member.value == operand.record_index())
            && operand.surface_patch_recipe_structure.is_some()
    });
    if has_surface_patch_operand {
        let mut member_ids = HashSet::new();
        for member in members {
            if !member_ids.insert(member.value) {
                return unmatched_selection(previous_state_id);
            }
        }
        let mut matched_operands = Vec::new();
        for member in members.iter().map(|member| &member.value) {
            let mut matches = operands.iter().filter(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == *member
            });
            let Some(operand) = matches.next().filter(|_| matches.next().is_none()) else {
                return unmatched_selection(previous_state_id);
            };
            matched_operands.push(operand);
        }
        if matched_operands
            .iter()
            .any(|operand| operand.surface_patch_recipe_structure.is_none())
        {
            return unmatched_selection(previous_state_id);
        }
        let state_id = previous_state_id.or_else(|| {
            let mut states = matched_operands
                .iter()
                .filter_map(|operand| operand.recipe_state_id);
            let state_id = states.next()?;
            (states.all(|candidate| candidate == state_id)
                && matched_operands
                    .iter()
                    .all(|operand| operand.recipe_state_id == Some(state_id)))
            .then_some(state_id)
        });
        let Some(state_id) = state_id else {
            return unmatched_selection(previous_state_id);
        };
        let mut edges = Vec::new();
        for operand in &matched_operands {
            let Some(edge) = operand.resolved_edge_slot else {
                return unmatched_selection(Some(state_id));
            };
            edges.push(edge);
        }
        let mut resolved_edges = Vec::new();
        for edge_slot in edges {
            if !resolved_edges.contains(&edge_slot) {
                resolved_edges.push(edge_slot);
            }
        }
        if resolved_edges.is_empty() {
            return unmatched_selection(Some(state_id));
        }
        return Ok(GroupEdges::state(state_id, resolved_edges));
    }
    let mut identity_matches = Vec::new();
    let mut identities_complete = true;
    for member in members.iter().map(|member| &member.value) {
        let mut matches = identity_operands.iter().filter(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.group_record_index == group.record_index
                && operand.record_index() == *member
        });
        let Some(operand) = matches.next().filter(|_| matches.next().is_none()) else {
            identities_complete = false;
            break;
        };
        identity_matches.push(operand);
    }
    let identity_matches = identities_complete.then_some(identity_matches);
    let transition_shared = shared_transition.is_some_and(|found| {
        let shared = treatment_radius.is_some()
            && identity_matches.as_deref().is_some_and(|identities| {
                transition_is_shared_by_sibling_group(group, identity_operands, identities)
            });
        *found |= shared;
        shared
    });
    let has_recipe_operands = members.iter().map(|member| &member.value).all(|member| {
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == *member
        });
        matches.next().is_some() && matches.next().is_none()
    });
    let has_unstructured_recipe_operand =
        members.iter().map(|member| &member.value).any(|member| {
            operands.iter().any(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == *member
                    && !operand.recipe_program.is_empty()
                    && !reads_edge_recipe(operand)
            })
        });
    if has_recipe_operands && has_unstructured_recipe_operand {
        return unmatched_selection(previous_state_id);
    }
    let has_standard_recipe_operands = members.iter().map(|member| &member.value).any(|member| {
        operands.iter().any(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == *member
                && reads_edge_recipe(operand)
        })
    });
    let has_concrete_recipe_evidence = members.iter().map(|member| &member.value).any(|member| {
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == *member
        });
        matches.next().is_some_and(|operand| {
            matches.next().is_none()
                && (operand.resolved_edge_slot.is_some()
                    || !operand.changed_boundary_edge_slots.is_empty()
                    || !operand.deleted_boundary_edge_slots.is_empty()
                    || !operand.treatment_radius_candidates.is_empty())
        })
    });
    let identity_transition_slots = if allow_edge_treatment_transition_chain
        && treatment_radius.is_none()
        && members.len() == 1
    {
        match identity_matches.as_deref() {
            Some([operand]) => {
                let edges = sorted_transition_slots(&operand.transition_edge_candidates);
                (!edges.is_empty()).then_some(edges)
            }
            _ => None,
        }
    } else {
        None
    };
    let identity_group_transition_slots = if let Some(first) = identity_matches
        .as_ref()
        .and_then(|matches| matches.first())
    {
        let edges = sorted_transition_slots(&first.transition_edge_candidates);
        if allow_edge_treatment_transition_chain && !edges.is_empty() {
            let mut uniform = true;
            if let Some(matches) = identity_matches.as_ref() {
                for operand in matches {
                    if !operand.layout().is_compact() {
                        uniform = false;
                        break;
                    }
                    let candidate = sorted_transition_slots(&operand.transition_edge_candidates);
                    if candidate != edges {
                        uniform = false;
                        break;
                    }
                }
            }
            uniform.then_some(edges)
        } else {
            None
        }
    } else {
        None
    };
    let recipe_supports_transition_chain = |chain: &[i64]| -> Result<bool, CodecError> {
        let mut member_operands = Vec::new();
        for member in members.iter().map(|member| &member.value) {
            let mut matches = operands.iter().filter(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == *member
            });
            let Some(operand) = matches.next().filter(|_| matches.next().is_none()) else {
                return Ok(false);
            };
            member_operands.push(operand);
        }
        Ok(transition_chain_is_supported_by_recipe(
            chain,
            members.len(),
            &member_operands,
        ))
    };
    let identity_transition_is_supported = match identity_transition_slots
        .as_deref()
        .or(identity_group_transition_slots.as_deref())
    {
        Some(chain) => recipe_supports_transition_chain(chain)?,
        None => false,
    };
    // A cardinality mismatch is a group-level transition proof, not a
    // member-to-edge assignment. Recipe evidence must therefore cover the
    // complete chain before it can replace the unresolved member identities.
    let identity_group_transition_is_admitted = match identity_group_transition_slots.as_deref() {
        Some(edges) => edges.len() == members.len() || recipe_supports_transition_chain(edges)?,
        None => false,
    };
    let identity_radius_slots = match (treatment_radius, identity_matches.as_ref()) {
        (Some(radius), Some(matches)) if !transition_shared => {
            radius_edge_identity_group_candidates(matches, radius)
        }
        _ => None,
    };
    let has_complete_identity_selection = identity_matches.as_ref().is_some_and(|operands| {
        !operands.is_empty()
            && (operands.iter().all(|operand| {
                operand.resolved_edge_slot.is_some() || !operand.resolved_edge_slots.is_empty()
            }) || identity_transition_slots.is_some()
                || identity_group_transition_is_admitted
                || identity_radius_slots.is_some())
    });
    let all_member_identities_are_lost =
        !members.is_empty() && group.lost_edge_references.len() == members.len();
    if let Some(identity_matches) = identity_matches.as_ref().filter(|_| {
        has_complete_identity_selection
            && !has_standard_recipe_operands
            && (!has_recipe_operands
                || !has_concrete_recipe_evidence
                || identity_transition_is_supported
                || all_member_identities_are_lost)
    }) {
        if identity_matches.is_empty() {
            return unmatched_selection(previous_state_id);
        }
        let Some(previous_state_id) = previous_state_id else {
            return unmatched_selection(None);
        };
        if identity_matches.iter().all(|operand| {
            operand.resolved_edge_slot.is_some() || !operand.resolved_edge_slots.is_empty()
        }) {
            let mut seen = HashSet::new();
            let mut edges = Vec::new();
            for edge_slot in identity_matches.iter().flat_map(|operand| {
                operand
                    .resolved_edge_slot
                    .iter()
                    .copied()
                    .chain(operand.resolved_edge_slots.iter().copied())
            }) {
                if seen.insert(edge_slot) {
                    edges.push(edge_slot);
                }
            }
            return Ok(GroupEdges::state(previous_state_id, edges));
        }
        if let Some(edges) = identity_radius_slots.as_ref() {
            return Ok(GroupEdges::state(previous_state_id, edges.iter().copied()));
        }
        if let Some(edges) = identity_group_transition_slots.as_ref() {
            return Ok(GroupEdges::state(previous_state_id, edges.iter().copied()));
        }
        if identity_matches.len() == 1 && identity_matches[0].resolved_edge_slot.is_none() {
            if let Some(edges) = identity_transition_slots.as_ref() {
                return Ok(GroupEdges::state(previous_state_id, edges.iter().copied()));
            }
        }
        return match partial_edges(
            identity_matches
                .iter()
                .map(|operand| (operand.id.as_str(), operand.resolved_edge_slot)),
            previous_state_id,
        ) {
            Some(selection) => Ok(selection),
            None => Ok(GroupEdges::Unread),
        };
    }
    if let Some(identity_matches) = identity_matches.as_ref().filter(|operands| {
        !operands.is_empty()
            && !has_standard_recipe_operands
            && (!has_recipe_operands || !has_concrete_recipe_evidence)
    }) {
        if let Some(previous_state_id) = previous_state_id {
            if let Some(selection) = partial_edges(
                identity_matches
                    .iter()
                    .map(|operand| (operand.id.as_str(), operand.resolved_edge_slot)),
                previous_state_id,
            ) {
                return Ok(selection);
            }
        }
    }
    let mut matched_operands = Vec::new();
    let mut member_identities = HashSet::new();
    for member in members.iter().map(|member| &member.value) {
        if !member_identities.insert(*member) {
            return unmatched_selection(previous_state_id);
        }
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == *member
        });
        let Some(operand) = matches.next() else {
            return unmatched_selection(previous_state_id);
        };
        if matches.next().is_some() {
            return unmatched_selection(previous_state_id);
        }
        matched_operands.push(operand);
    }
    let recipe_state_id = || {
        let mut states = matched_operands
            .iter()
            .filter_map(|operand| operand.recipe_state_id);
        let state = states.next()?;
        (states.all(|candidate| candidate == state)
            && matched_operands
                .iter()
                .all(|operand| operand.recipe_state_id == Some(state)))
        .then_some(state)
    };
    let transition_state_id = previous_state_id;
    let Some(previous_state_id) = transition_state_id.or_else(recipe_state_id) else {
        return if group.lost_edge_references.is_empty() {
            Ok(GroupEdges::Unread)
        } else {
            Ok(GroupEdges::Unresolved)
        };
    };
    let lost_selection = || unmatched_selection(Some(previous_state_id));
    let has_member_conflict = identity_matches.as_ref().is_some_and(|identities| {
        matched_operands
            .iter()
            .zip(identities)
            .any(|(operand, identity)| {
                matches!(
                    (resolved_edge_operand(operand), identity.resolved_edge_slot),
                    (Some(recipe), Some(id)) if recipe != id
                )
            })
    });
    let mut exact_slots = (!has_member_conflict).then(Vec::new);
    if let Some(slots) = exact_slots.as_mut() {
        for operand in &matched_operands {
            let Some(slot) = resolved_edge_operand(operand) else {
                exact_slots = None;
                break;
            };
            slots.push(slot);
        }
    }
    if !has_member_conflict && exact_slots.is_none() {
        exact_slots = clause_edge_group_assignment(&matched_operands, ctx)?;
    }
    if !has_member_conflict && exact_slots.is_none() {
        exact_slots = unique_edge_group_assignment(&matched_operands, ctx)?;
    }
    if !has_member_conflict && exact_slots.is_none() && allow_edge_treatment_transition_chain {
        exact_slots = first_side_pair_edge_group_assignment(&matched_operands, ctx)?;
        if exact_slots.is_none() {
            exact_slots = primary_side_changed_group_assignment(&matched_operands, ctx)?;
        }
        assumptions.first_side_pair = exact_slots.is_some();
    }
    if !has_member_conflict && exact_slots.is_none() {
        exact_slots = changed_reference_edge_group_candidates(&matched_operands, ctx)?;
    }
    let mut transition_slots = || -> Result<Option<Vec<i64>>, CodecError> {
        let mut slots = match treatment_radius {
            Some(radius) => radius_edge_group_candidates(&matched_operands, radius),
            None => None,
        };
        if slots.is_none() {
            slots = match (treatment_radius, identity_matches.as_ref()) {
                (Some(radius), Some(operands)) if !transition_shared => {
                    radius_edge_identity_group_candidates(operands, radius)
                }
                _ => None,
            };
        }
        if slots.is_none() {
            slots = context_only_edge_group_candidates(matched_operands.iter().map(|operand| {
                (
                    resolved_edge_operand(operand),
                    operand.changed_boundary_edge_slots.as_slice(),
                )
            }));
        }
        if slots.is_none() {
            slots = changed_boundary_count_edge_group_candidates(
                matched_operands
                    .iter()
                    .map(|operand| operand.recipe_selectors.as_slice()),
            );
        }
        if slots.is_none() {
            slots = deleted_reference_edge_group_candidates(&matched_operands, ctx)?;
        }
        if slots.is_none() {
            slots = common_deleted_edge_group_candidates(matched_operands.iter().map(|operand| {
                (
                    !operand.changed_boundary_edge_slots.is_empty(),
                    operand.deleted_boundary_edge_slots.as_slice(),
                )
            }));
        }
        if slots.is_none() && allow_edge_treatment_transition_chain {
            slots = contextual_deleted_edge_group_candidates(&matched_operands, ctx)?;
        }
        if slots.is_none() && allow_edge_treatment_transition_chain {
            slots = result_boundary_reference_edge_group_candidates(&matched_operands);
        }
        if slots.is_none() && allow_edge_treatment_transition_chain {
            slots = deleted_boundary_edge_group_candidates(&matched_operands);
        }
        if slots.is_none() && allow_edge_treatment_transition_chain {
            slots = shared_reference_deleted_edge_group_candidates(&matched_operands, ctx)?;
            assumptions.deleted_set = slots.is_some();
        }
        if slots.is_none() {
            slots = scope_partition_edge_group_candidates(group, groups, operands, members);
        }
        Ok(slots)
    };
    let transition_complete_slots = match (
        allow_edge_treatment_transition_chain,
        treatment_radius,
        identity_matches.as_deref(),
    ) {
        (true, Some(radius), Some(identities))
            if exact_slots.is_none() && transition_state_id.is_some() && !transition_shared =>
        {
            transition_complete_edge_group_candidates(&matched_operands, identities, radius)
        }
        _ => None,
    };
    let resolved_slots = exact_slots.or(transition_complete_slots);
    let resolved_slots = if has_member_conflict {
        None
    } else if resolved_slots.is_some() || transition_state_id.is_none() {
        resolved_slots
    } else if has_standard_recipe_operands {
        // Standard recipes resolve member by member; their group may also
        // take the edges its transition deletes.
        if allow_edge_treatment_transition_chain {
            let slots = shared_reference_deleted_edge_group_candidates(&matched_operands, ctx)?;
            assumptions.deleted_set = slots.is_some();
            slots
        } else {
            None
        }
    } else {
        transition_slots()?
    };
    let Some(resolved_slots) = resolved_slots else {
        if !group.lost_edge_references.is_empty() {
            return lost_selection();
        }
        if has_standard_recipe_operands {
            let peeled = (!has_member_conflict && allow_edge_treatment_transition_chain)
                .then(|| primary_side_peeled_edges(&matched_operands))
                .flatten();
            return Ok(partial_edges(
                matched_operands.iter().enumerate().map(|(index, operand)| {
                    let edge = resolved_edge_operand(operand)
                        .or_else(|| peeled.as_ref().and_then(|slots| slots[index]));
                    (operand.id.as_str(), edge)
                }),
                previous_state_id,
            )
            .unwrap_or(GroupEdges::Unread));
        }
        let peeled = (!has_member_conflict && allow_edge_treatment_transition_chain)
            .then(|| primary_side_peeled_edges(&matched_operands))
            .flatten();
        let mut combined_edges = Vec::new();
        let mut conflicts = Vec::with_capacity(matched_operands.len());
        for (index, operand) in matched_operands.iter().enumerate() {
            let recipe = resolved_edge_operand(operand)
                .or_else(|| peeled.as_ref().and_then(|slots| slots[index]));
            let identity = identity_matches
                .as_ref()
                .and_then(|identities| identities[index].resolved_edge_slot);
            let (combined, conflict) = match (recipe, identity) {
                (Some(recipe), Some(identity)) if recipe != identity => (None, true),
                (recipe, identity) => (recipe.or(identity), false),
            };
            conflicts.push(conflict);
            combined_edges.push(combined);
        }
        if combined_edges.iter().all(Option::is_some) {
            let mut edges = Vec::new();
            for edge_slot in combined_edges.into_iter().flatten() {
                if !edges.contains(&edge_slot) {
                    edges.push(edge_slot);
                }
            }
            return Ok(GroupEdges::state(previous_state_id, edges));
        }
        let mut partial_members = Vec::new();
        for ((operand, resolved), conflict) in
            matched_operands.iter().zip(combined_edges).zip(conflicts)
        {
            let carries_transition_evidence = identity_matches.is_some()
                || transition_state_id.is_none()
                || !operand.changed_boundary_edge_slots.is_empty();
            if resolved.is_some() || carries_transition_evidence || conflict {
                partial_members.push((operand.id.as_str(), resolved));
            }
        }
        return match partial_edges(partial_members, previous_state_id) {
            Some(selection) => Ok(selection),
            None => unmatched_selection(Some(previous_state_id)),
        };
    };
    let mut edges = Vec::new();
    for edge_slot in resolved_slots {
        if !edges.contains(&edge_slot) {
            edges.push(edge_slot);
        }
    }
    Ok(GroupEdges::state(previous_state_id, edges))
}

fn hem_edges(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    ctx: &DecodeContext<'_>,
) -> Result<GroupEdges, CodecError> {
    let selection = edge_group(
        group,
        groups,
        operands,
        identity_operands,
        previous_state_id,
        ctx,
    )?;
    if selection != GroupEdges::Unread {
        return Ok(selection);
    }
    let Some(previous_state_id) = previous_state_id else {
        return Ok(selection);
    };
    let [crate::records::identity::Located { value: member, .. }] = group.members() else {
        return Ok(selection);
    };
    let mut matching_operands = operands.iter().filter(|operand| {
        native_stream(&operand.id) == native_stream(&group.id)
            && operand.scope_record_index == group.scope_record_index
            && operand.record_index() == *member
    });
    let Some(operand) = matching_operands
        .next()
        .filter(|_| matching_operands.next().is_none())
    else {
        return Ok(selection);
    };
    let Some(edge) = hem_transition_edge_slot(operand) else {
        return Ok(selection);
    };
    Ok(GroupEdges::state(previous_state_id, vec![edge]))
}

/// Return the one historical edge a single-member Hem operand identifies.
///
/// A directly resolved operand is preferred. The transition proof is the
/// fallback used by the compact recipe form, where the operand carries only
/// the changed support boundaries and the selectorless edge context.
pub(crate) fn resolved_hem_edge_slot(
    operand: &DesignEdgeOperand,
    previous_state_id: Option<i64>,
) -> Option<i64> {
    if let Some(edge) = operand.resolved_edge_slot {
        return Some(edge);
    }
    previous_state_id?;
    hem_transition_edge_slot(operand)
}

/// Check recipe evidence before an exact edge-treatment transition chain
/// replaces persistent recipe or identity context.
///
/// Changed and deleted recipe boundaries are hard evidence. A deleted edge
/// proven by a recipe but absent from the treatment chain contradicts that
/// chain. A member with deleted boundaries must also share at least one edge
/// with the chain. When any member has changed or deleted boundary evidence,
/// every edge in the exact chain must occur in the group's combined recipe
/// boundary set. The set includes the selected reference contexts because a
/// structured recipe can carry the operation edge on a reference face that is
/// not the operand's primary candidate face.
fn transition_chain_is_supported_by_recipe(
    chain: &[i64],
    member_count: usize,
    operands: &[&DesignEdgeOperand],
) -> bool {
    if operands.len() != member_count {
        return false;
    }
    let mut all_recipe_edges = Vec::new();
    for operand in operands {
        let resolved = resolved_edge_operand(operand);
        if let Some(edge) = resolved {
            if operand.deleted_boundary_edge_slots.contains(&edge) && !chain.contains(&edge) {
                return false;
            }
        }
        if !operand.deleted_boundary_edge_slots.is_empty()
            && !operand
                .deleted_boundary_edge_slots
                .iter()
                .any(|edge| chain.contains(edge))
        {
            return false;
        }
        for edge in operand
            .changed_boundary_edge_slots
            .iter()
            .chain(&operand.deleted_boundary_edge_slots)
            .copied()
            .chain(edge_operand_reference_edge_sets(operand).flatten().copied())
        {
            all_recipe_edges.push(edge);
        }
    }
    all_recipe_edges.sort_unstable_by(Ord::cmp);
    all_recipe_edges.dedup();
    all_recipe_edges.is_empty() || chain.iter().all(|edge| all_recipe_edges.contains(edge))
}

fn hem_transition_edge_slot(operand: &DesignEdgeOperand) -> Option<i64> {
    let reference_contexts = operand.recipe_reference_contexts.as_slice();
    let mut empty_contexts = reference_contexts
        .iter()
        .filter(|context| context.changed_reference_edge_slots.is_empty());
    let empty_context = empty_contexts
        .next()
        .filter(|_| empty_contexts.next().is_none())?;
    if !empty_context.result_faces.is_empty()
        || !empty_context.preceding_faces.is_empty()
        || !empty_context.preceding_support_face_slots.is_empty()
        || reference_contexts.iter().any(|context| {
            !context.changed_reference_edge_slots.is_empty()
                && (context.result_faces.is_empty()
                    || context.preceding_support_face_slots.is_empty())
        })
    {
        return None;
    }
    unique_hem_transition_edge_candidate(
        &operand.changed_boundary_edge_slots,
        reference_contexts
            .iter()
            .map(|context| context.changed_reference_edge_slots.as_slice()),
    )
}

fn unique_hem_transition_edge_candidate<'a>(
    changed_boundary_edges: &[i64],
    reference_edge_sets_input: impl IntoIterator<Item = &'a [i64]>,
) -> Option<i64> {
    let mut reference_edge_sets: Vec<&'a [i64]> = Vec::new();
    for edges in reference_edge_sets_input {
        reference_edge_sets.push(edges);
    }
    if reference_edge_sets.is_empty()
        || reference_edge_sets
            .iter()
            .filter(|edges| edges.is_empty())
            .count()
            != 1
    {
        return None;
    }
    let mut support_edges = Vec::new();
    for edge in reference_edge_sets
        .iter()
        .flat_map(|edges| edges.iter().copied())
    {
        support_edges.push(edge);
    }
    support_edges.sort_unstable_by(Ord::cmp);
    support_edges.dedup();
    if support_edges.is_empty()
        || support_edges
            .iter()
            .any(|edge| !changed_boundary_edges.contains(edge))
    {
        return None;
    }
    let mut candidates = Vec::new();
    for edge in changed_boundary_edges
        .iter()
        .copied()
        .filter(|edge| !support_edges.contains(edge))
    {
        candidates.push(edge);
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    match candidates.as_slice() {
        [edge] => Some(*edge),
        _ => None,
    }
}

fn partial_edges<'a>(
    members: impl IntoIterator<Item = (&'a str, Option<i64>)>,
    state_id: i64,
) -> Option<GroupEdges> {
    let mut slots = Vec::new();
    let mut unresolved = Vec::new();
    for (identity, edge) in members {
        match edge {
            Some(edge) if slots.contains(&edge) => {}
            Some(edge) => slots.push(edge),
            None => unresolved.push(identity.to_owned()),
        }
    }
    (!unresolved.is_empty() && !slots.is_empty()).then_some(GroupEdges::State {
        state_id,
        slots,
        unresolved,
        inferred: false,
    })
}

fn context_only_edge_group_candidates<'a>(
    members: impl IntoIterator<Item = (Option<i64>, &'a [i64])>,
) -> Option<Vec<i64>> {
    let mut edges = Vec::new();
    for (resolved, changed_candidates) in members {
        match resolved {
            Some(edge) => {
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
            None if changed_candidates.is_empty() => {}
            None => return None,
        }
    }
    (!edges.is_empty()).then_some(edges)
}

/// The edges of a group whose members each have a proven edge or endpoint
/// clauses that bind edges. The members select distinct edges, so the
/// selection is proven when one assignment is possible, or when the members
/// name together as many edges as the group has members.
fn clause_edge_group_assignment(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let mut candidate_sets = Vec::new();
    for operand in operands {
        let candidates = match resolved_edge_operand(operand) {
            Some(edge) => vec![edge],
            None if operand.clause_edge_slots.is_empty() => return Ok(None),
            None => operand.clause_edge_slots.clone(),
        };
        candidate_sets.push(candidates);
    }
    if let Some(edges) = unique_bipartite_assignment(&candidate_sets, ctx)? {
        return Ok(Some(edges));
    }
    let edges = candidate_sets
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>();
    if edges.len() != operands.len() || bipartite_assignment(&candidate_sets, None, ctx)?.is_none()
    {
        return Ok(None);
    }
    Ok(Some(edges.into_iter().collect()))
}

fn unique_edge_group_assignment(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    if operands.is_empty() {
        return Ok(None);
    }
    let mut candidate_sets = Vec::new();
    for operand in operands {
        let candidates = if let Some(edge) = resolved_edge_operand(operand) {
            Some(EdgeAssignmentCandidates::Edges(vec![edge]))
        } else {
            edge_group_assignment_candidates(
                &operand.recipe_selectors,
                edge_operand_reference_edge_sets(operand),
            )
        };
        let Some(candidates) = candidates else {
            return Ok(None);
        };
        if matches!(candidates, EdgeAssignmentCandidates::Context)
            && !operand.clause_edge_slots.is_empty()
        {
            return Ok(None);
        }
        candidate_sets.push(candidates);
    }
    unique_edge_assignment(&candidate_sets, ctx)
}

pub(super) fn changed_reference_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let mut candidate_sets = Vec::new();
    for operand in operands {
        let mut changed_sets = operand
            .recipe_reference_contexts
            .iter()
            .map(|context| context.changed_reference_edge_slots.as_slice())
            .filter(|edges| !edges.is_empty());
        let Some(first) = changed_sets.next() else {
            return Ok(None);
        };
        let mut candidates = Vec::new();
        for edge in first {
            candidates.push(*edge);
        }
        for changed in changed_sets {
            candidates.retain(|candidate| changed.contains(candidate));
        }
        candidates.sort_unstable_by(Ord::cmp);
        candidates.dedup();
        if candidates.is_empty() {
            return Ok(None);
        }
        candidate_sets.push(candidates);
    }
    unique_bipartite_assignment(&candidate_sets, ctx)
}

fn deleted_reference_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let mut reference_candidates = Vec::new();
    let mut deleted_candidates = Vec::new();
    for operand in operands {
        let mut candidates = Vec::new();
        for edge in operand
            .recipe_reference_contexts
            .iter()
            .flat_map(|context| context.changed_reference_edge_slots.iter().copied())
        {
            candidates.push(edge);
        }
        candidates.sort_unstable_by(Ord::cmp);
        candidates.dedup();
        reference_candidates.push(candidates);
        let mut deleted = Vec::new();
        for edge in &operand.deleted_boundary_edge_slots {
            deleted.push(*edge);
        }
        deleted_candidates.push(deleted);
    }
    unique_deleted_reference_assignment(&reference_candidates, &deleted_candidates, ctx)
}

fn unique_deleted_reference_assignment(
    reference_candidates: &[Vec<i64>],
    deleted_candidates: &[Vec<i64>],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    if reference_candidates.len() != deleted_candidates.len() {
        return Ok(None);
    }
    let mut candidate_sets = Vec::new();
    for (references, deleted) in reference_candidates.iter().zip(deleted_candidates) {
        let mut candidates = Vec::new();
        for edge in references
            .iter()
            .copied()
            .filter(|edge| deleted.contains(edge))
        {
            candidates.push(edge);
        }
        candidates.sort_unstable_by(Ord::cmp);
        candidates.dedup();
        if candidates.is_empty() {
            return Ok(None);
        }
        candidate_sets.push(candidates);
    }
    unique_bipartite_assignment(&candidate_sets, ctx)
}

#[derive(Debug, PartialEq)]
pub(super) enum EdgeAssignmentCandidates {
    Context,
    Edges(Vec<i64>),
}

// `None` means the record claims an edge operand but its proofs do not admit a
// candidate. `Context` means the recipe has no edge-assignment proof and the
// record only contributes topology context to its neighboring operands.
pub(super) fn edge_group_assignment_candidates<'a>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    reference_edge_sets: impl IntoIterator<Item = &'a [i64]>,
) -> Option<EdgeAssignmentCandidates> {
    let mut reference_edge_sets = reference_edge_sets
        .into_iter()
        .filter(|edges| !edges.is_empty());
    if !selector_contexts.is_empty() {
        return edge_assignment_candidates(selector_contexts, reference_edge_sets)
            .map(EdgeAssignmentCandidates::Edges);
    }
    let (Some(first), Some(second)) = (reference_edge_sets.next(), reference_edge_sets.next())
    else {
        return Some(EdgeAssignmentCandidates::Context);
    };
    let mut candidates = Vec::new();
    for &edge in first {
        candidates.push(edge);
    }
    candidates.retain(|candidate| second.contains(candidate));
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    (!candidates.is_empty()).then_some(EdgeAssignmentCandidates::Edges(candidates))
}

pub(super) fn radius_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
    radius: f64,
) -> Option<Vec<i64>> {
    if operands.is_empty() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let tolerance = EPS_EDGE_RESOLVE_RADIUS_EDGE_GROUP_CANDIDATES_E9 * (1.0 + radius.abs());
    let mut chain = Vec::new();
    for operand in operands {
        if let Some(edge) = resolved_edge_operand(operand) {
            chain.push(edge);
        }
        for edge in operand
            .treatment_radius_candidates
            .iter()
            .filter(|candidate| (candidate.radius.get() - radius).abs() <= tolerance)
            .map(|candidate| candidate.edge_slot)
        {
            chain.push(edge);
        }
    }
    chain.sort_unstable_by(Ord::cmp);
    chain.dedup();
    if chain.is_empty() {
        return None;
    }
    for operand in operands {
        let has_radius_candidate = operand
            .treatment_radius_candidates
            .iter()
            .any(|candidate| (candidate.radius.get() - radius).abs() <= tolerance);
        if resolved_edge_operand(operand).is_none()
            && !has_radius_candidate
            && !operand.changed_boundary_edge_slots.is_empty()
        {
            return None;
        }
    }
    Some(chain)
}

/// Resolve a treatment group whose identity members have no exact slot. The
/// operation transition is the proof: every member identity carries the same
/// transition edge set, every edge in that set blends at the group radius,
/// every member's deleted predecessor edges are a nonempty subset of it, and
/// the members' union is the whole set. A single-member group also proves its
/// edge when the transition is the radius-qualified subset of its deleted
/// set: every radius candidate on the member lies in the transition, so no
/// deleted edge outside it carries competing treatment evidence.
fn transition_complete_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
    identities: &[&DesignEdgeIdentityOperand],
    radius: f64,
) -> Option<Vec<i64>> {
    if operands.is_empty()
        || operands.len() != identities.len()
        || !radius.is_finite()
        || radius <= 0.0
        || identities.iter().any(|identity| {
            identity.resolved_edge_slot.is_some() || !identity.resolved_edge_slots.is_empty()
        })
    {
        return None;
    }
    let tolerance = EPS_EDGE_RESOLVE_RADIUS_EDGE_GROUP_CANDIDATES_E9 * (1.0 + radius.abs());
    let [first, rest @ ..] = identities else {
        return None;
    };
    let transition = sorted_transition_slots(&first.transition_edge_candidates);
    if transition.is_empty()
        || rest.iter().any(|identity| {
            sorted_transition_slots(&identity.transition_edge_candidates) != transition
                || identity.treatment_radius_candidates != first.treatment_radius_candidates
        })
    {
        return None;
    }
    let mut blended = first
        .treatment_radius_candidates
        .iter()
        .filter(|candidate| (candidate.radius.get() - radius).abs() <= tolerance)
        .map(|candidate| candidate.edge_slot)
        .collect::<Vec<_>>();
    blended.sort_unstable_by(Ord::cmp);
    blended.dedup();
    if blended != transition {
        return None;
    }
    let mut union = Vec::new();
    for operand in operands {
        if operand.deleted_boundary_edge_slots.is_empty() {
            return None;
        }
        if operands.len() != 1
            && operand
                .deleted_boundary_edge_slots
                .iter()
                .any(|edge| transition.binary_search(edge).is_err())
        {
            return None;
        }
        union.extend(operand.deleted_boundary_edge_slots.iter().copied());
    }
    union.sort_unstable_by(Ord::cmp);
    union.dedup();
    if union == transition {
        return Some(union);
    }
    if operands.len() == 1
        && transition
            .iter()
            .all(|edge| union.binary_search(edge).is_ok())
        && identities.iter().all(|identity| {
            identity
                .treatment_radius_candidates
                .iter()
                .all(|candidate| transition.binary_search(&candidate.edge_slot).is_ok())
        })
    {
        return Some(transition);
    }
    None
}

/// Whether an identity of another group in the group's scope carries the
/// group's transition edge set. The set then states the edges of several
/// groups together.
fn transition_is_shared_by_sibling_group(
    group: &DesignConstructionOperandGroup,
    identity_operands: &[DesignEdgeIdentityOperand],
    identities: &[&DesignEdgeIdentityOperand],
) -> bool {
    let Some(first) = identities.first() else {
        return false;
    };
    let transition = sorted_transition_slots(&first.transition_edge_candidates);
    let stream = native_stream(&group.id);
    !transition.is_empty()
        && identity_operands.iter().any(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == group.scope_record_index
                && operand.group_record_index != group.record_index
                && sorted_transition_slots(&operand.transition_edge_candidates) == transition
        })
}

/// One edge group to which a Fillet scope's radius store assigns a radius.
pub(crate) struct ScopeTreatmentGroup<'a> {
    /// The construction group of the assignment, when the scope has it.
    pub(crate) group: Option<&'a DesignConstructionOperandGroup>,
    /// The constant radius of the assignment.
    pub(crate) radius: Option<f64>,
}

/// The inputs that every edge-treatment group of one scope shares.
#[derive(Clone, Copy)]
pub(crate) struct ScopeTreatmentInputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) operands: &'a [DesignEdgeOperand],
    pub(crate) identity_operands: &'a [DesignEdgeIdentityOperand],
    pub(crate) vertex_operands: &'a [DesignEdgeTreatmentVertexOperand],
    pub(crate) histories: &'a [crate::history_records::AsmHistory],
    pub(crate) previous_state_id: Option<i64>,
}

impl<'a> ScopeTreatmentInputs<'a> {
    fn with_radius(self, treatment_radius: Option<f64>) -> EdgeTreatmentInputs<'a> {
        EdgeTreatmentInputs {
            groups: self.groups,
            operands: self.operands,
            identity_operands: self.identity_operands,
            vertex_operands: self.vertex_operands,
            histories: self.histories,
            previous_state_id: self.previous_state_id,
            treatment_radius,
        }
    }
}

/// The edges of one group of a Fillet scope and the losses they charge.
pub(crate) struct ScopeGroupSelection<E = GroupEdges> {
    pub(crate) edges: E,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

/// Resolve the groups of one Fillet scope, in the order of `scope_groups`.
/// A group without a construction group has no selection.
///
/// When an identity of one group carries the transition edge set of another
/// group, the scope is first read with the leftover partition. The scope
/// keeps that first reading when it gives every group a historical
/// selection, except groups whose every member is a lost reference. When
/// neither applies, every group keeps the selection that its own proofs give.
fn fillet_scope_groups(
    scope_groups: &[ScopeTreatmentGroup<'_>],
    input: ScopeTreatmentInputs<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<Option<ScopeGroupSelection>>, CodecError> {
    if scope_groups
        .iter()
        .any(|scope_group| scope_group.group.is_none())
    {
        return resolved_scope_pass(scope_groups, input, None, ctx);
    }
    let mut shared = false;
    let mut selections = resolved_scope_pass(scope_groups, input, Some(&mut shared), ctx)?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if partition_leftover_treatment_groups(scope_groups, &mut selections, input)
        || !shared
        || shared_pass_is_complete(scope_groups, &selections)
    {
        return Ok(selections.into_iter().map(Some).collect());
    }
    resolved_scope_pass(scope_groups, input, None, ctx)
}

/// Whether the shared-transition pass gives every group a historical
/// selection, except groups whose every member is a lost reference.
fn shared_pass_is_complete(
    scope_groups: &[ScopeTreatmentGroup<'_>],
    selections: &[ScopeGroupSelection],
) -> bool {
    scope_groups.len() == selections.len()
        && scope_groups
            .iter()
            .zip(selections)
            .all(|(scope_group, selection)| {
                matches!(selection.edges, GroupEdges::State { .. })
                    || scope_group.group.is_some_and(|group| {
                        !group.members().is_empty()
                            && group.lost_edge_references.len() == group.members().len()
                    })
            })
}

fn resolved_scope_pass(
    scope_groups: &[ScopeTreatmentGroup<'_>],
    input: ScopeTreatmentInputs<'_>,
    mut shared_transition: Option<&mut bool>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<Option<ScopeGroupSelection>>, CodecError> {
    let mut selections = Vec::new();
    for scope_group in scope_groups {
        let Some(group) = scope_group.group else {
            selections.push(None);
            continue;
        };
        let mut losses = Vec::new();
        let edges = treatment_group(
            group,
            input.with_radius(scope_group.radius),
            shared_transition.as_deref_mut(),
            ctx,
            &mut losses,
        )?;
        selections.push(Some(ScopeGroupSelection { edges, losses }));
    }
    Ok(selections)
}

/// Give the one native group of a Fillet scope the transition edges that
/// the other groups of the scope do not take, and report whether it did.
///
/// The transition edge set of an identity is the union of the edges of every
/// group in the scope, and every group that carries it is in `groups`. Each
/// other group with members has a complete historical selection inside that
/// set, or every member of that group is a lost reference and the group
/// contributes the edges its selection states. The other groups' edges are
/// disjoint. The target group has a constant radius, and its distinct
/// members are identities that carry the set and the same radius
/// candidates, have no exact slot and no recipe operand. The leftover set is
/// nonempty, holds at least one edge per member, and blends every edge at
/// the group radius.
fn partition_leftover_treatment_groups(
    groups: &[ScopeTreatmentGroup<'_>],
    selections: &mut [ScopeGroupSelection],
    input: ScopeTreatmentInputs<'_>,
) -> bool {
    let Some(previous_state_id) = input.previous_state_id else {
        return false;
    };
    if groups.len() != selections.len() || groups.len() < 2 {
        return false;
    }
    let mut native = selections
        .iter()
        .enumerate()
        .filter(|(_, selection)| selection.edges == GroupEdges::Unread)
        .map(|(index, _)| index);
    let (Some(target), None) = (native.next(), native.next()) else {
        return false;
    };
    let (Some(target_group), Some(radius)) = (groups[target].group, groups[target].radius) else {
        return false;
    };
    if !radius.is_finite() || radius <= 0.0 {
        return false;
    }
    let stream = native_stream(&target_group.id);
    let mut members = HashSet::new();
    let mut identities = Vec::new();
    for member in target_group.members() {
        if !members.insert(member.value) {
            return false;
        }
        let mut matches = input.identity_operands.iter().filter(|operand| {
            native_stream(&operand.id) == stream
                && operand.scope_record_index == target_group.scope_record_index
                && operand.group_record_index == target_group.record_index
                && operand.record_index() == member.value
        });
        let Some(identity) = matches.next().filter(|_| matches.next().is_none()) else {
            return false;
        };
        if identity.resolved_edge_slot.is_some()
            || !identity.resolved_edge_slots.is_empty()
            || input.operands.iter().any(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == target_group.scope_record_index
                    && operand.record_index() == member.value
            })
        {
            return false;
        }
        identities.push(identity);
    }
    let [first, rest @ ..] = identities.as_slice() else {
        return false;
    };
    let transition = sorted_transition_slots(&first.transition_edge_candidates);
    if transition.is_empty()
        || rest.iter().any(|identity| {
            sorted_transition_slots(&identity.transition_edge_candidates) != transition
                || identity.treatment_radius_candidates != first.treatment_radius_candidates
        })
    {
        return false;
    }
    let mut taken = HashSet::new();
    for (index, (scope_group, selection)) in groups.iter().zip(selections.iter()).enumerate() {
        if index == target {
            continue;
        }
        let Some(group) = scope_group.group else {
            return false;
        };
        if native_stream(&group.id) != stream
            || group.scope_record_index != target_group.scope_record_index
        {
            return false;
        }
        let all_lost = group.lost_edge_references.len() == group.members().len();
        let edges = match &selection.edges {
            GroupEdges::State {
                state_id,
                slots,
                unresolved,
                ..
            } if *state_id == previous_state_id && (unresolved.is_empty() || all_lost) => {
                slots.as_slice()
            }
            GroupEdges::Unresolved | GroupEdges::Unread
                if group.members().is_empty() || all_lost =>
            {
                &[]
            }
            _ => return false,
        };
        for edge in edges {
            if !taken.insert(*edge) {
                return false;
            }
        }
    }
    if input.identity_operands.iter().any(|operand| {
        native_stream(&operand.id) == stream
            && operand.scope_record_index == target_group.scope_record_index
            && sorted_transition_slots(&operand.transition_edge_candidates) == transition
            && !groups.iter().any(|scope_group| {
                scope_group
                    .group
                    .is_some_and(|group| group.record_index == operand.group_record_index)
            })
    }) {
        return false;
    }
    let leftover = transition
        .iter()
        .copied()
        .filter(|slot| !taken.contains(slot))
        .collect::<Vec<_>>();
    if taken.iter().any(|slot| !transition.contains(slot)) || leftover.len() < identities.len() {
        return false;
    }
    let tolerance = EPS_EDGE_RESOLVE_RADIUS_EDGE_GROUP_CANDIDATES_E9 * (1.0 + radius.abs());
    if leftover.iter().any(|slot| {
        !first.treatment_radius_candidates.iter().any(|candidate| {
            candidate.edge_slot == *slot && (candidate.radius.get() - radius).abs() <= tolerance
        })
    }) {
        return false;
    }
    let GroupEdges::State {
        state_id,
        slots,
        unresolved,
        ..
    } = GroupEdges::state(previous_state_id, leftover)
    else {
        return false;
    };
    let target_selection = &mut selections[target];
    target_selection.edges = GroupEdges::State {
        state_id,
        slots,
        unresolved,
        inferred: true,
    };
    target_selection.losses.push(
        crate::loss::F3dLossCode::HistoricalEdgeSelectionLeftoverAssumed.note(format!(
            "Group {} is read with the assumption that it takes the transition edges that the other groups of its scope do not take.",
            target_group.id
        )),
    );
    true
}

fn radius_edge_identity_group_candidates(
    operands: &[&DesignEdgeIdentityOperand],
    radius: f64,
) -> Option<Vec<i64>> {
    if operands.is_empty() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let tolerance =
        EPS_EDGE_RESOLVE_RADIUS_EDGE_IDENTITY_GROUP_CANDIDATES_E9 * (1.0 + radius.abs());
    // Radius candidates on identity operands describe the complete operation
    // transition, not one member. They prove a group only when that group has
    // one member. A multi-member group requires an exact contribution from
    // every identity; recipe-local radius candidates are handled separately.
    let use_transition_radius = operands.len() == 1;
    let mut chain = Vec::new();
    for operand in operands {
        let mut contribution = Vec::new();
        for edge in operand
            .resolved_edge_slot
            .iter()
            .copied()
            .chain(operand.resolved_edge_slots.iter().copied())
        {
            contribution.push(edge);
        }
        if use_transition_radius {
            for edge in operand
                .treatment_radius_candidates
                .iter()
                .filter(|candidate| (candidate.radius.get() - radius).abs() <= tolerance)
                .map(|candidate| candidate.edge_slot)
            {
                contribution.push(edge);
            }
        }
        if contribution.is_empty() {
            return None;
        }
        for edge in contribution {
            chain.push(edge);
        }
    }
    chain.sort_unstable_by(Ord::cmp);
    chain.dedup();
    (!chain.is_empty()).then_some(chain)
}

/// Assign the members of a treatment group whose first sides name three face
/// references. Such a member's candidates are the transition-deleted edges
/// that two of its three first-side reference lanes share, when the three
/// lanes share no edge. Every other member contributes its proven edge. The
/// group resolves when exactly one assignment gives each member a distinct
/// candidate.
fn first_side_pair_edge_group_assignment(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let mut candidate_sets = Vec::new();
    let mut has_pair_member = false;
    for operand in operands {
        if let Some(edge) = resolved_edge_operand(operand) {
            candidate_sets.push(vec![edge]);
            continue;
        }
        let Some(candidates) = first_side_pair_edge_candidates(operand) else {
            return Ok(None);
        };
        has_pair_member = true;
        candidate_sets.push(candidates);
    }
    if !has_pair_member {
        return Ok(None);
    }
    unique_bipartite_assignment(&candidate_sets, ctx)
}

fn is_absent_reference_context(
    context: &crate::records::topology::historical_context::DesignEdgeRecipeReferenceContext,
) -> bool {
    context.result_faces.is_empty()
        && context.result_face_boundary_ids.is_empty()
        && context.result_shared_edge_slots.is_empty()
        && context.preceding_faces.is_empty()
        && context.preceding_face_boundary_ids.is_empty()
        && context.preceding_support_face_slots.is_empty()
        && context.preceding_support_face_boundary_ids.is_empty()
        && context.shared_edge_slots.is_empty()
        && context.changed_shared_edge_slots.is_empty()
        && context.changed_reference_edge_slots.is_empty()
}

fn first_side_pair_edge_candidates(operand: &DesignEdgeOperand) -> Option<Vec<i64>> {
    if !operand.clause_edge_slots.is_empty() {
        return None;
    }
    let ordinals = primary_side_reference_ordinals(operand)?;
    if ordinals.len() < 3 {
        return None;
    }
    let mut contexts = Vec::with_capacity(ordinals.len());
    for ordinal in ordinals {
        let context = operand.recipe_reference_contexts.get(ordinal)?;
        if usize::try_from(context.reference_ordinal).ok()? != ordinal {
            return None;
        }
        contexts.push(context);
    }
    let live_contexts = if contexts.len() == 3 {
        let non_absent = contexts
            .iter()
            .copied()
            .filter(|context| !is_absent_reference_context(context))
            .collect::<Vec<_>>();
        if non_absent.len() == 2 {
            non_absent
        } else {
            contexts
        }
    } else {
        let non_absent = contexts
            .into_iter()
            .filter(|context| !is_absent_reference_context(context))
            .collect::<Vec<_>>();
        if non_absent.len() != 3 {
            return None;
        }
        non_absent
    };
    if let [a, b] = live_contexts.as_slice() {
        if !a.shared_edge_slots.is_empty() && !b.shared_edge_slots.is_empty() {
            let mut candidates = a
                .shared_edge_slots
                .iter()
                .copied()
                .filter(|edge| {
                    b.shared_edge_slots.contains(edge)
                        && operand.transition_deleted_edge_slots.contains(edge)
                })
                .collect::<Vec<_>>();
            candidates.sort_unstable_by(Ord::cmp);
            candidates.dedup();
            if !candidates.is_empty() {
                return Some(candidates);
            }
        }
        return first_side_pair_changed_candidates(
            &live_contexts,
            &operand.transition_deleted_edge_slots,
        );
    }
    let mut lanes = Vec::with_capacity(3);
    let mut all_present = true;
    for context in &live_contexts {
        let lane = if context.shared_edge_slots.is_empty() {
            context.changed_reference_edge_slots.as_slice()
        } else {
            context.shared_edge_slots.as_slice()
        };
        if lane.is_empty() {
            all_present = false;
            break;
        }
        lanes.push(lane);
    }
    if all_present {
        if let [a, b, c] = lanes.as_slice() {
            if a.iter().any(|edge| b.contains(edge) && c.contains(edge)) {
                return None;
            }
            let mut candidates = Vec::new();
            for (left, right) in [(a, b), (a, c), (b, c)] {
                for edge in *left {
                    if right.contains(edge) && operand.transition_deleted_edge_slots.contains(edge)
                    {
                        candidates.push(*edge);
                    }
                }
            }
            candidates.sort_unstable_by(Ord::cmp);
            candidates.dedup();
            if !candidates.is_empty() {
                return Some(candidates);
            }
        }
    }
    first_side_pair_changed_candidates(&live_contexts, &operand.transition_deleted_edge_slots)
}

/// Fallback for three-reference first sides whose shared lanes have no pairwise
/// overlap (e.g., an empty lane or shared lanes missing a transition-deleted
/// edge). Requires at least two non-empty changed-reference lanes, no triple
/// overlap when all three are non-empty, and every raw pairwise match to be
/// present in `transition_deleted_edge_slots`.
fn first_side_pair_changed_candidates(
    contexts: &[&crate::records::topology::historical_context::DesignEdgeRecipeReferenceContext],
    transition_deleted: &[i64],
) -> Option<Vec<i64>> {
    if transition_deleted.is_empty() {
        return None;
    }
    let shared_lanes = contexts
        .iter()
        .map(|context| context.shared_edge_slots.as_slice())
        .filter(|lane| !lane.is_empty())
        .collect::<Vec<_>>();
    for (i, left) in shared_lanes.iter().enumerate() {
        for right in &shared_lanes[i + 1..] {
            if left.iter().any(|edge| right.contains(edge)) {
                return None;
            }
        }
    }
    let changed_lanes = contexts
        .iter()
        .map(|context| context.changed_reference_edge_slots.as_slice())
        .filter(|lane| !lane.is_empty())
        .collect::<Vec<_>>();
    if changed_lanes.len() < 2 {
        return None;
    }
    if let [a, b, c] = changed_lanes.as_slice() {
        if a.iter().any(|edge| b.contains(edge) && c.contains(edge)) {
            return None;
        }
    }
    let mut candidates = Vec::new();
    for (i, left) in changed_lanes.iter().enumerate() {
        for right in &changed_lanes[i + 1..] {
            for edge in *left {
                if right.contains(edge) {
                    candidates.push(*edge);
                }
            }
        }
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    if candidates.is_empty()
        || !candidates
            .iter()
            .all(|edge| transition_deleted.contains(edge))
    {
        return None;
    }
    Some(candidates)
}

fn primary_side_reference_ordinals(operand: &DesignEdgeOperand) -> Option<Vec<usize>> {
    let structure = operand.recipe_structure.as_ref()?;
    if structure.root != 2 || structure.sides.len() != 2 {
        return None;
    }
    let side = structure.sides.first()?;
    let mut ordinals = side.reference_ordinals().collect::<Option<Vec<_>>>()?;
    ordinals.sort_unstable_by(Ord::cmp);
    ordinals.dedup();
    Some(ordinals)
}

fn primary_side_changed_group_candidate_sets(
    operands: &[&DesignEdgeOperand],
) -> Option<Vec<Vec<i64>>> {
    let mut candidate_sets = Vec::with_capacity(operands.len());
    let mut has_ambiguous_member = false;
    for operand in operands {
        if let Some(edge) = resolved_edge_operand(operand) {
            candidate_sets.push(vec![edge]);
            continue;
        }
        let candidates = if operand.clause_edge_slots.is_empty() {
            primary_side_changed_reference_candidates(operand)
                .or_else(|| first_side_pair_edge_candidates(operand))?
        } else {
            operand.clause_edge_slots.clone()
        };
        has_ambiguous_member = true;
        candidate_sets.push(candidates);
    }
    has_ambiguous_member.then_some(candidate_sets)
}

fn primary_side_changed_group_assignment(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let Some(candidate_sets) = primary_side_changed_group_candidate_sets(operands) else {
        return Ok(None);
    };
    unique_bipartite_assignment(&candidate_sets, ctx)
}

/// Settle any members forced to a single distinct edge by fixed-point
/// singleton peeling inside a complete primary-side candidate-covered group.
fn primary_side_peeled_edges(operands: &[&DesignEdgeOperand]) -> Option<Vec<Option<i64>>> {
    let mut work = primary_side_changed_group_candidate_sets(operands)?;
    let mut used = HashSet::new();
    for set in &work {
        if let [edge] = set.as_slice() {
            if !used.insert(*edge) {
                return None;
            }
        }
    }
    loop {
        let mut changed = false;
        for set in &mut work {
            if set.len() <= 1 {
                continue;
            }
            let before = set.len();
            set.retain(|edge| !used.contains(edge));
            if set.is_empty() {
                return None;
            }
            if set.len() < before {
                changed = true;
                if let [edge] = set.as_slice() {
                    if !used.insert(*edge) {
                        return None;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let settled = work
        .into_iter()
        .map(|set| (set.len() == 1).then(|| set[0]))
        .collect::<Vec<_>>();
    let newly_settled = operands
        .iter()
        .zip(&settled)
        .any(|(operand, edge)| resolved_edge_operand(operand).is_none() && edge.is_some());
    newly_settled.then_some(settled)
}

fn unique_edge_assignment(
    candidate_sets: &[EdgeAssignmentCandidates],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let mut edge_candidate_sets = Vec::new();
    for candidates in candidate_sets {
        let EdgeAssignmentCandidates::Edges(edges) = candidates else {
            continue;
        };
        let mut copied_edges = Vec::new();
        for edge in edges {
            copied_edges.push(*edge);
        }
        edge_candidate_sets.push(copied_edges);
    }
    unique_bipartite_assignment(&edge_candidate_sets, ctx)
}

fn edge_assignment_candidates<'a>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    shared_edge_sets: impl IntoIterator<Item = &'a [i64]>,
) -> Option<Vec<i64>> {
    let slots = if !selector_contexts.is_empty()
        && selector_contexts
            .iter()
            .all(|selector| !selector.incidence_matching_edge_slots.is_empty())
    {
        SelectorSlots::Incidence
    } else {
        SelectorSlots::BoundaryCount
    };
    corroborated_edge_candidates(selector_contexts, shared_edge_sets, slots)
}

fn unique_bipartite_assignment(
    candidate_sets: &[Vec<i64>],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    if candidate_sets.is_empty() {
        return Ok(None);
    }
    let mut normalized = ctx.alloc_filled(
        candidate_sets.len(),
        Vec::<i64>::new(),
        "f3d edge normalized groups",
    )?;
    for (source, candidates) in candidate_sets.iter().zip(&mut normalized) {
        *candidates = ctx.alloc_filled(source.len(), 0, "f3d edge normalized candidates")?;
        candidates.copy_from_slice(source);
        candidates.sort_unstable_by(Ord::cmp);
        candidates.dedup();
        if candidates.is_empty() {
            return Ok(None);
        }
    }
    let Some(assignment) = bipartite_assignment(&normalized, None, ctx)? else {
        return Ok(None);
    };
    for (member, edge) in assignment.iter().copied().enumerate() {
        if bipartite_assignment(&normalized, Some((member, edge)), ctx)?.is_some() {
            return Ok(None);
        }
    }
    Ok(Some(assignment))
}

fn bipartite_assignment(
    candidate_sets: &[Vec<i64>],
    forbidden: Option<(usize, i64)>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    fn augment(
        member: usize,
        (candidate_sets, forbidden): (&[Vec<i64>], Option<(usize, i64)>),
        visited: &mut HashSet<i64>,
        edge_members: &mut HashMap<i64, usize>,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let _depth = Some((ctx.enter_nested("f3d edge assignment search"))?);
        for edge in &candidate_sets[member] {
            if forbidden == Some((member, *edge)) || visited.contains(edge) {
                continue;
            }

            visited.insert(*edge);
            let displaced = edge_members.get(edge).copied();
            let assignable = match displaced {
                Some(displaced) => augment(
                    displaced,
                    (candidate_sets, forbidden),
                    visited,
                    edge_members,
                    ctx,
                )?,
                None => true,
            };
            if assignable {
                edge_members.insert(*edge, member);
                return Ok(true);
            }
        }
        Ok(false)
    }

    let mut edge_members = HashMap::new();
    for member in 0..candidate_sets.len() {
        let assigned = ({
            let mut visited = HashSet::new();
            augment(
                member,
                (candidate_sets, forbidden),
                &mut visited,
                &mut edge_members,
                ctx,
            )
        })?;
        if !assigned {
            return Ok(None);
        }
    }
    let mut assignment = ctx.alloc_filled(candidate_sets.len(), 0, "f3d edge assignment")?;
    for (edge, member) in edge_members {
        assignment[member] = edge;
    }
    Ok(Some(assignment))
}

/// Members of one construction operand group: `(identity, resolved edge slot,
/// deleted boundary edge slots)`.
#[derive(Clone)]
struct EdgeGroupMember<'a> {
    identity: u32,
    resolved_edge: Option<i64>,
    deleted_boundary_edges: &'a [i64],
}

fn scope_partition_edge_group_candidates<'a>(
    target: &DesignConstructionOperandGroup,
    groups: &'a [DesignConstructionOperandGroup],
    operands: &'a [DesignEdgeOperand],
    target_members: &[crate::records::identity::Located<u32>],
) -> Option<Vec<i64>> {
    let stream = native_stream(&target.id)?;
    let mut scope_groups = Vec::new();
    let mut target_ordinal = None;
    for group in groups.iter().filter(|group| {
        native_stream(&group.id) == Some(stream)
            && group.scope_record_index == target.scope_record_index
            && group.lost_edge_references.is_empty()
            && !(if group.id == target.id {
                target_members
            } else {
                group.members()
            })
            .is_empty()
    }) {
        let group_members = if group.id == target.id {
            target_members
        } else {
            group.members()
        };
        let mut members = Vec::new();
        let mut complete = true;
        for member in group_members.iter().map(|member| &member.value) {
            let mut matches = operands.iter().filter(|operand| {
                native_stream(&operand.id) == Some(stream)
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == *member
            });
            let Some(operand) = matches.next().filter(|_| matches.next().is_none()) else {
                complete = false;
                break;
            };
            members.push(EdgeGroupMember {
                identity: operand.record_index(),
                resolved_edge: resolved_edge_operand(operand),
                deleted_boundary_edges: &operand.deleted_boundary_edge_slots,
            });
        }
        if !complete {
            continue;
        }
        if group.id == target.id {
            target_ordinal = Some(scope_groups.len());
        }
        scope_groups.push(members);
    }
    let target_ordinal = target_ordinal?;
    partition_unique_incomplete_edge_group(target_ordinal, &scope_groups)
}

fn partition_unique_incomplete_edge_group(
    target_ordinal: usize,
    groups: &[Vec<EdgeGroupMember<'_>>],
) -> Option<Vec<i64>> {
    if groups.len() < 2 || target_ordinal >= groups.len() {
        return None;
    }
    let mut identities = HashSet::new();
    let mut universe = None::<Vec<i64>>;
    for member in groups.iter().flatten() {
        if !identities.insert(member.identity) {
            return None;
        }
        let mut deleted = Vec::new();
        for edge in member.deleted_boundary_edges {
            deleted.push(*edge);
        }
        deleted.sort_unstable_by(Ord::cmp);
        deleted.dedup();
        if deleted.is_empty()
            || universe
                .as_ref()
                .is_some_and(|universe| *universe != deleted)
        {
            return None;
        }
        universe.get_or_insert(deleted);
    }
    let universe = universe?;
    if identities.len() != universe.len() {
        return None;
    }
    let mut incomplete = groups
        .iter()
        .enumerate()
        .filter(|(_, group)| group.iter().any(|member| member.resolved_edge.is_none()))
        .map(|(ordinal, _)| ordinal);
    if incomplete.next() != Some(target_ordinal) || incomplete.next().is_some() {
        return None;
    }
    let mut reserved = Vec::new();
    for (ordinal, group) in groups.iter().enumerate() {
        if ordinal == target_ordinal {
            continue;
        }
        for member in group {
            let resolved = member.resolved_edge.as_ref()?;
            if !universe.contains(resolved) || reserved.contains(resolved) {
                return None;
            }
            reserved.push(*resolved);
        }
    }
    let mut target = Vec::new();
    for candidate in universe
        .into_iter()
        .filter(|candidate| !reserved.contains(candidate))
    {
        target.push(candidate);
    }
    if target.len() != groups[target_ordinal].len()
        || groups[target_ordinal]
            .iter()
            .filter_map(|member| member.resolved_edge)
            .any(|resolved| !target.contains(&resolved))
    {
        return None;
    }
    Some(target)
}

fn common_deleted_edge_group_candidates<'a>(
    members: impl IntoIterator<Item = (bool, &'a [i64])>,
) -> Option<Vec<i64>> {
    let mut candidate_sets = members
        .into_iter()
        .filter_map(|(edge_bearing, candidates)| edge_bearing.then_some(candidates));
    let first = candidate_sets.next()?;
    let mut member_count = 1;
    let mut candidates = Vec::new();
    for candidate in first {
        candidates.push(*candidate);
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    for candidate_set in candidate_sets {
        member_count += 1;
        let mut normalized = Vec::new();
        for candidate in candidate_set {
            normalized.push(*candidate);
        }
        normalized.sort_unstable_by(Ord::cmp);
        normalized.dedup();
        if normalized != candidates {
            return None;
        }
    }
    (candidates.len() == member_count).then_some(candidates)
}

/// Resolve a treatment group whose recipe members expose the complete deleted
/// predecessor-edge set, but do not expose one edge candidate per member.
///
/// The deleted set is an exact group proof only when every member has a full
/// structured recipe context, every deleted edge is a changed predecessor
/// boundary, each member contributes contextual evidence for at least one
/// deleted edge, and the group-wide set has one edge per member. The context
/// requirement excludes topology deletions that are visible only in the
/// feature transition; the cardinality requirement excludes a member recipe
/// that represents an edge chain rather than one selected edge.
fn deleted_boundary_edge_group_candidates(operands: &[&DesignEdgeOperand]) -> Option<Vec<i64>> {
    if operands.is_empty() {
        return None;
    }
    let mut deleted = Vec::new();
    let mut contextual = Vec::new();
    for operand in operands {
        if operand.recipe_structure.is_none()
            || operand.recipe_references.is_empty()
            || crate::records::dimensions::reference_lanes(&operand.recipe_references).len()
                != operand.recipe_reference_contexts.len()
            || operand.recipe_reference_contexts.is_empty()
            || operand.deleted_boundary_edge_slots.is_empty()
            || operand.deleted_boundary_edge_slots.iter().any(|edge| {
                !operand.preceding_boundary_edge_slots.contains(edge)
                    || !operand.changed_boundary_edge_slots.contains(edge)
            })
        {
            return None;
        }
        let mut member_contextual = false;
        for edge in operand
            .recipe_reference_contexts
            .iter()
            .flat_map(|context| context.changed_reference_edge_slots.iter().copied())
            .filter(|edge| operand.deleted_boundary_edge_slots.contains(edge))
        {
            member_contextual = true;
            contextual.push(edge);
        }
        if !member_contextual {
            return None;
        }
        for edge in &operand.deleted_boundary_edge_slots {
            deleted.push(*edge);
        }
    }
    deleted.sort_unstable_by(Ord::cmp);
    deleted.dedup();
    contextual.sort_unstable_by(Ord::cmp);
    contextual.dedup();
    (deleted.len() == operands.len()
        && deleted
            .iter()
            .all(|edge| contextual.binary_search(edge).is_ok()))
    .then_some(deleted)
}

/// Resolve a treatment group when the deleted predecessor-edge set is complete
/// at group level but one or more members lack an operation-level deletion.
///
/// A member is admitted only through a recipe context that names one of the
/// deleted predecessor edges. The contextual candidate sets must have exactly
/// one perfect assignment; otherwise the group remains native. This handles a
/// legacy group whose transition records consolidate one member's deletion
/// while retaining the member-to-edge relation in the recipe references.
fn contextual_deleted_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    if operands.is_empty() {
        return Ok(None);
    }
    let mut deleted = Vec::new();
    let mut has_deleted_member = false;
    for operand in operands {
        if operand.recipe_structure.is_none()
            || operand.recipe_references.is_empty()
            || crate::records::dimensions::reference_lanes(&operand.recipe_references).len()
                != operand.recipe_reference_contexts.len()
            || operand.recipe_reference_contexts.is_empty()
        {
            return Ok(None);
        }
        for edge in &operand.deleted_boundary_edge_slots {
            if !operand.preceding_boundary_edge_slots.contains(edge)
                || !operand.changed_boundary_edge_slots.contains(edge)
            {
                return Ok(None);
            }
            deleted.push(*edge);
            has_deleted_member = true;
        }
    }
    if !has_deleted_member {
        return Ok(None);
    }
    deleted.sort_unstable_by(Ord::cmp);
    deleted.dedup();
    if deleted.len() != operands.len() {
        return Ok(None);
    }

    let mut candidate_sets = Vec::new();
    for operand in operands {
        let mut candidates = Vec::new();
        for edge in operand
            .recipe_reference_contexts
            .iter()
            .flat_map(|context| context.changed_reference_edge_slots.iter().copied())
            .filter(|edge| deleted.binary_search(edge).is_ok())
        {
            candidates.push(edge);
        }
        candidates.sort_unstable_by(Ord::cmp);
        candidates.dedup();
        candidate_sets.push(candidates);
    }
    let Some(mut assignment) = unique_bipartite_assignment(&candidate_sets, ctx)? else {
        return Ok(None);
    };
    assignment.sort_unstable_by(Ord::cmp);
    Ok(Some(assignment))
}

fn shared_reference_deleted_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<i64>>, CodecError> {
    let Some(first) = operands.first() else {
        return Ok(None);
    };
    let deleted = &first.transition_deleted_edge_slots;
    if deleted.len() != operands.len()
        || operands
            .iter()
            .any(|operand| operand.transition_deleted_edge_slots != *deleted)
    {
        return Ok(None);
    }
    let mut candidate_sets = Vec::new();
    let mut covered = HashSet::new();
    for operand in operands {
        if resolved_edge_operand(operand).is_some_and(|edge| deleted.binary_search(&edge).is_err())
        {
            return Ok(None);
        }
        let [first_side, second_side] = operand.recipe_reference_contexts.as_slice() else {
            return Ok(None);
        };
        if operand.recipe_structure.is_none()
            || first_side.preceding_faces.len() != 1
            || second_side.preceding_faces.len() != 1
            || first_side.preceding_faces == second_side.preceding_faces
        {
            return Ok(None);
        }
        let mut candidates = first_side
            .changed_reference_edge_slots
            .iter()
            .copied()
            .filter(|edge| second_side.changed_reference_edge_slots.contains(edge))
            .collect::<Vec<_>>();
        candidates.sort_unstable();
        candidates.dedup();
        if candidates.is_empty()
            || candidates
                .iter()
                .any(|edge| deleted.binary_search(edge).is_err())
        {
            return Ok(None);
        }
        covered.extend(candidates.iter().copied());
        candidate_sets.push(candidates);
    }
    if covered.len() != deleted.len() || bipartite_assignment(&candidate_sets, None, ctx)?.is_none()
    {
        return Ok(None);
    }
    Ok(Some(deleted.clone()))
}

/// Resolve a legacy single-member treatment whose selected edge persists in
/// the result boundary instead of appearing in the operand boundary delta.
///
/// The zero-payload two-side recipe supplies support references but no direct
/// edge entry. A result-boundary edge named by at least two changed-reference
/// contexts is admitted only when it is the sole such edge and is absent from
/// the operand's preceding candidate boundary. This leaves deleted-edge and
/// ambiguous reference sets native.
fn result_boundary_reference_edge_group_candidates(
    operands: &[&DesignEdgeOperand],
) -> Option<Vec<i64>> {
    let [operand] = operands else {
        return None;
    };
    let structure = operand.recipe_structure.as_ref()?;
    if structure.root != 2
        || structure.sides.len() != 2
        || structure.sides.iter().any(|side| {
            side.scalars.len() != 2 || side.payload_prefix != [0] || !side.entries.is_empty()
        })
        || operand.recipe_references.is_empty()
        || crate::records::dimensions::reference_lanes(&operand.recipe_references).len()
            != operand.recipe_reference_contexts.len()
        || operand.recipe_reference_contexts.is_empty()
        || !operand.changed_boundary_edge_slots.is_empty()
        || !operand.deleted_boundary_edge_slots.is_empty()
    {
        return None;
    }
    let mut candidates = Vec::new();
    for edge in operand
        .recipe_reference_contexts
        .iter()
        .flat_map(|context| context.changed_reference_edge_slots.iter().copied())
        .filter(|edge| operand.result_boundary_edge_slots.contains(edge))
    {
        candidates.push(edge);
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    let [candidate] = candidates.as_slice() else {
        return None;
    };
    if operand.preceding_boundary_edge_slots.contains(candidate)
        || operand
            .recipe_reference_contexts
            .iter()
            .filter(|context| context.changed_reference_edge_slots.contains(candidate))
            .count()
            < 2
    {
        return None;
    }
    Some(vec![*candidate])
}

fn changed_boundary_count_edge_group_candidates<'a>(
    members: impl IntoIterator<
        Item = &'a [crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    >,
) -> Option<Vec<i64>> {
    let mut member_count = 0;
    let mut candidates = Vec::new();
    for selectors in members {
        if selectors.is_empty() {
            return None;
        }
        member_count += 1;
        for edge in selectors
            .iter()
            .flat_map(|selector| selector.boundary_count_matching_edge_slots.iter().copied())
        {
            candidates.push(edge);
        }
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    (member_count > 0 && candidates.len() == member_count).then_some(candidates)
}

/// Whether the recipe program of `operand` has the standard structure, or
/// names faces between which the owning transition deletes closed edges.
pub(crate) fn reads_edge_recipe(operand: &DesignEdgeOperand) -> bool {
    operand.recipe_structure.is_some() || !operand.clause_edge_slots.is_empty()
}

pub(crate) fn resolved_edge_operand(operand: &DesignEdgeOperand) -> Option<i64> {
    if !operand.recipe_program.is_empty() && !reads_edge_recipe(operand) {
        return None;
    }
    operand
        .resolved_edge_slot
        .or_else(|| primary_terminal_reference_shared_edge(operand))
        .or_else(|| primary_side_changed_reference_edge(operand))
        .or_else(|| secondary_side_neighbor_edge(operand))
}

/// Bind `edge`, which the two-clause tail of `operand` selects, when the
/// standard rules select no edge. Returns whether `edge` is bound.
pub(crate) fn bind_two_clause_edge(operand: &mut DesignEdgeOperand, edge: i64) -> bool {
    if resolved_edge_operand(operand).is_some()
        || operand
            .resolved_edge_slot
            .is_some_and(|stored| stored != edge)
    {
        return false;
    }
    operand.resolved_edge_slot = Some(edge);
    operand.two_clause_edge_slot.0 = Some(edge);
    true
}

pub(crate) fn side_neighbor_assumed(operand: &DesignEdgeOperand) -> bool {
    (operand.recipe_program.is_empty() || operand.recipe_structure.is_some())
        && operand.resolved_edge_slot.is_none()
        && primary_terminal_reference_shared_edge(operand).is_none()
        && primary_side_changed_reference_edge(operand).is_none()
        && secondary_side_neighbor_edge(operand).is_some()
}

pub(crate) fn note_side_neighbor_assumption(
    operand: &DesignEdgeOperand,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let note = crate::loss::F3dLossCode::HistoricalEdgeSelectionSideNeighborAssumed.note(format!(
        "Operand {} selects the primary-side edge adjacent to the sole secondary-side shared edge on their common support face.",
        operand.id
    ));
    if !losses.contains(&note) {
        losses.push(note);
    }
}

fn secondary_side_neighbor_edge(operand: &DesignEdgeOperand) -> Option<i64> {
    let candidates = primary_side_changed_reference_candidates(operand)?;
    if candidates.len() != 2 {
        return None;
    }
    let structure = operand.recipe_structure.as_ref()?;
    if structure
        .sides
        .iter()
        .filter(|side| side.entries.is_empty())
        .count()
        != 1
    {
        return None;
    }
    let primary = primary_side_reference_ordinals(operand)?;
    let secondary = &structure.sides[1];
    let mut refs = std::iter::once(secondary.header_value)
        .chain(secondary.scalars.iter().copied())
        .filter(|value| *value != 0)
        .map(|value| usize::try_from(value).ok()?.checked_sub(1))
        .collect::<Option<Vec<_>>>()?;
    refs.sort_unstable();
    refs.dedup();
    let [a, b] = refs.as_slice() else {
        return None;
    };
    let common = primary
        .iter()
        .filter(|ordinal| refs.contains(ordinal))
        .collect::<Vec<_>>();
    let [common] = common.as_slice() else {
        return None;
    };
    let context = |ordinal: usize| {
        operand
            .recipe_reference_contexts
            .get(ordinal)
            .filter(|context| usize::try_from(context.reference_ordinal).ok() == Some(ordinal))
    };
    let first = context(*a)?;
    let second = context(*b)?;
    let mut neighbors = first
        .changed_reference_edge_slots
        .iter()
        .copied()
        .filter(|edge| second.changed_reference_edge_slots.contains(edge))
        .collect::<Vec<_>>();
    neighbors.sort_unstable();
    neighbors.dedup();
    let [neighbor] = neighbors.as_slice() else {
        return None;
    };
    let [face] = context(**common)?.preceding_faces.as_slice() else {
        return None;
    };
    let face = face
        .as_str()
        .rsplit_once('#')?
        .1
        .split(':')
        .next()?
        .parse::<i64>()
        .ok()?;
    let mut selected = candidates.into_iter().filter(|edge| {
        operand
            .changed_boundary_edge_contexts
            .iter()
            .any(|context| {
                context.edge_slot == *edge
                    && context.incident_loops.iter().any(|loop_| {
                        loop_.face_slot == face
                            && (loop_.next_edge_slot == *neighbor
                                || loop_.previous_edge_slot == *neighbor)
                    })
            })
    });
    let edge = selected.next()?;
    selected.next().is_none().then_some(edge)
}

/// The first-side reading of an operand whose endpoint clauses bind no edge.
fn primary_side_changed_reference_candidates(operand: &DesignEdgeOperand) -> Option<Vec<i64>> {
    if operand.transition_deleted_edge_slots.is_empty() || !operand.clause_edge_slots.is_empty() {
        return None;
    }
    primary_side_changed_reference_evidence(operand)
}

fn primary_side_changed_reference_evidence(operand: &DesignEdgeOperand) -> Option<Vec<i64>> {
    let ordinals = primary_side_reference_ordinals(operand)?;
    let [first_ordinal, second_ordinal] = ordinals.as_slice() else {
        return None;
    };
    let first = operand.recipe_reference_contexts.get(*first_ordinal)?;
    let second = operand.recipe_reference_contexts.get(*second_ordinal)?;
    if usize::try_from(first.reference_ordinal).ok()? != *first_ordinal
        || usize::try_from(second.reference_ordinal).ok()? != *second_ordinal
        || first.changed_reference_edge_slots.is_empty()
        || second.changed_reference_edge_slots.is_empty()
    {
        return None;
    }
    let mut shared = Vec::new();
    for &edge in &first.changed_reference_edge_slots {
        if second.changed_reference_edge_slots.contains(&edge)
            && (operand.transition_deleted_edge_slots.is_empty()
                || operand.transition_deleted_edge_slots.contains(&edge))
            && !shared.contains(&edge)
        {
            shared.push(edge);
        }
    }
    shared.sort_unstable_by(Ord::cmp);
    (!shared.is_empty()).then_some(shared)
}

/// Edges that at least two primary-side face references of a two-sided recipe
/// share as changed reference edges, restricted to the transition-deleted
/// edges when that set is known.
pub(crate) fn primary_side_changed_reference_pair_evidence(
    operand: &DesignEdgeOperand,
) -> Option<Vec<i64>> {
    let ordinals = primary_side_reference_ordinals(operand)?;
    if ordinals.len() < 2 {
        return None;
    }
    let mut lanes = Vec::with_capacity(ordinals.len());
    for &ordinal in &ordinals {
        let context = operand.recipe_reference_contexts.get(ordinal)?;
        if usize::try_from(context.reference_ordinal).ok()? != ordinal {
            return None;
        }
        lanes.push(&context.changed_reference_edge_slots);
    }
    let mut shared = Vec::new();
    for (index, first) in lanes.iter().enumerate() {
        for second in &lanes[index + 1..] {
            for &edge in *first {
                if second.contains(&edge)
                    && (operand.transition_deleted_edge_slots.is_empty()
                        || operand.transition_deleted_edge_slots.contains(&edge))
                    && !shared.contains(&edge)
                {
                    shared.push(edge);
                }
            }
        }
    }
    shared.sort_unstable_by(Ord::cmp);
    (!shared.is_empty()).then_some(shared)
}

/// Resolve the selected edge of a two-sided historical recipe whose primary
/// side names two face references sharing one transition-deleted changed edge
/// slot, optionally narrowed by selector incidence or clause-triplet edges.
fn primary_side_changed_reference_edge(operand: &DesignEdgeOperand) -> Option<i64> {
    let shared = primary_side_changed_reference_candidates(operand)?;
    if let [edge] = shared.as_slice() {
        return Some(*edge);
    }
    if shared.len() < 2 || operand.recipe_selectors.is_empty() {
        return None;
    }
    let unique_narrowed = |sets: Vec<Vec<i64>>| -> Option<i64> {
        if sets.is_empty() {
            return None;
        }
        let mut kept = shared.clone();
        for set in sets {
            kept.retain(|edge| set.contains(edge));
        }
        match kept.as_slice() {
            [edge] => Some(*edge),
            _ => None,
        }
    };
    let incidence_sets = operand
        .recipe_selectors
        .iter()
        .filter(|selector| !selector.incidence_matching_edge_slots.is_empty())
        .map(|selector| selector.incidence_matching_edge_slots.clone())
        .collect::<Vec<_>>();
    let triplet_sets = operand
        .recipe_selectors
        .iter()
        .flat_map(|selector| selector.clauses.iter().flatten())
        .filter_map(|clause| {
            let [left, right] = &clause.triplet_edge_slots;
            if left.is_empty() || right.is_empty() {
                return None;
            }
            let overlap = left
                .iter()
                .copied()
                .filter(|edge| right.contains(edge))
                .collect::<Vec<_>>();
            (!overlap.is_empty()).then_some(overlap)
        })
        .collect::<Vec<_>>();
    let by_incidence = unique_narrowed(incidence_sets);
    let by_triplet = unique_narrowed(triplet_sets);
    match (by_incidence, by_triplet) {
        (Some(a), Some(b)) if a != b => None,
        (a, b) => a.or(b),
    }
}

/// Resolve the selected edge of a zero-payload terminal recipe from the two
/// support-face references in its primary side.
fn primary_terminal_reference_shared_edge(operand: &DesignEdgeOperand) -> Option<i64> {
    if !operand.recipe_reference_contexts.is_empty() {
        return None;
    }
    let structure = operand.recipe_structure.as_ref()?;
    if structure.root != 2
        || structure.sides.len() != 2
        || structure.sides.iter().any(|side| {
            side.scalars.len() != 2 || side.payload_prefix != [0] || !side.entries.is_empty()
        })
    {
        return None;
    }

    let primary = &structure.sides[0];
    let mut reference_ordinals = std::iter::once(primary.header_value)
        .chain(primary.scalars.iter().copied())
        .filter(|value| *value != 0)
        .map(|value| usize::try_from(value).ok()?.checked_sub(1));
    let (Some(first_ordinal), Some(second_ordinal)) =
        (reference_ordinals.next()?, reference_ordinals.next()?)
    else {
        return None;
    };
    if reference_ordinals.next().is_some() {
        return None;
    }
    if first_ordinal == second_ordinal {
        return None;
    }
    let first = operand.terminal_reference_edge_slots.get(first_ordinal)?;
    let second = operand.terminal_reference_edge_slots.get(second_ordinal)?;
    if first.is_empty() || second.is_empty() {
        return None;
    }

    let mut candidate = None;
    for edge in first.iter().copied().filter(|edge| second.contains(edge)) {
        if candidate.is_some_and(|selected| selected != edge) {
            return None;
        }
        candidate = Some(edge);
    }
    candidate.filter(|edge| operand.terminal_boundary_edge_slots.contains(edge))
}

pub(super) fn edge_operand_reference_edge_sets(
    operand: &DesignEdgeOperand,
) -> impl Iterator<Item = &[i64]> + '_ {
    let terminal = operand.recipe_reference_contexts.is_empty();
    let source_count = if terminal {
        operand.terminal_reference_edge_slots.len()
    } else {
        operand.recipe_reference_contexts.len()
    };
    let selected_count = operand
        .local_topology_references
        .as_ref()
        .map_or(source_count, Vec::len);
    (0..selected_count).filter_map(move |selected| {
        let source = match &operand.local_topology_references {
            Some(ordinals) => usize::try_from(ordinals.get(selected)?.get())
                .ok()?
                .checked_sub(1)?,
            None => selected,
        };
        if terminal {
            operand
                .terminal_reference_edge_slots
                .get(source)
                .map(Vec::as_slice)
        } else {
            operand
                .recipe_reference_contexts
                .get(source)
                .map(|context| context.changed_reference_edge_slots.as_slice())
        }
    })
}

pub(crate) fn resolved_edge_candidate_intersection<'a, I>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    shared_edge_sets: I,
) -> Option<i64>
where
    I: IntoIterator<Item = &'a [i64]>,
    I::IntoIter: Clone,
{
    let ordered = shared_edge_sets.into_iter();
    let has_reference_sets = ordered.clone().next().is_some();
    let shared_edge_sets = ordered.filter(|edges| !edges.is_empty());
    let references_unavailable = has_reference_sets && shared_edge_sets.clone().next().is_none();
    let reference_candidates = (shared_edge_sets.clone().take(2).count() == 2)
        .then(|| unique_edge_set_intersection(&shared_edge_sets));
    if reference_candidates == Some(EdgeSetIntersection::Disjoint) {
        return None;
    }
    let reference = match reference_candidates {
        Some(EdgeSetIntersection::Unique(edge)) => Some(edge),
        _ => None,
    };
    let incidence = (!references_unavailable)
        .then(|| {
            corroborated_edge_intersection(
                selector_contexts,
                &shared_edge_sets,
                SelectorSlots::Incidence,
            )
        })
        .flatten();
    let boundary_count = (!references_unavailable)
        .then(|| {
            corroborated_edge_intersection(
                selector_contexts,
                &shared_edge_sets,
                SelectorSlots::BoundaryCount,
            )
        })
        .flatten();
    let common_triplet =
        corroborated_common_triplet_intersection(selector_contexts, &shared_edge_sets);
    let cross_clause_triplet =
        corroborated_cross_clause_triplet_intersection(selector_contexts, &shared_edge_sets);
    let mut proofs = [
        reference,
        incidence,
        boundary_count,
        common_triplet,
        cross_clause_triplet,
    ]
    .into_iter()
    .flatten();
    let edge = proofs.next()?;
    proofs.all(|proof| proof == edge).then_some(edge)
}

pub(crate) fn unique_incidence_edge_shared_by_reference_faces<'a, I>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    reference_edge_sets: I,
) -> Option<i64>
where
    I: IntoIterator<Item = &'a [i64]>,
    I::IntoIter: Clone,
{
    let reference_edge_sets = reference_edge_sets.into_iter();
    let mut candidate = None;
    for edge in selector_contexts
        .iter()
        .flat_map(|selector| selector.incidence_matching_edge_slots.iter().copied())
    {
        if candidate == Some(edge) {
            continue;
        }
        let mut distinct_matches = 0;
        for (index, edges) in reference_edge_sets.clone().enumerate() {
            if !edges.contains(&edge)
                || reference_edge_sets.clone().take(index).any(|prior| {
                    prior.iter().all(|value| edges.contains(value))
                        && edges.iter().all(|value| prior.contains(value))
                })
            {
                continue;
            }
            distinct_matches += 1;
            if distinct_matches == 2 {
                break;
            }
        }
        if distinct_matches == 2 {
            if candidate.is_some() {
                return None;
            }
            candidate = Some(edge);
        }
    }
    candidate
}

fn corroborated_common_triplet_intersection<'a>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    shared_edge_sets: &(impl Iterator<Item = &'a [i64]> + Clone),
) -> Option<i64> {
    let edge_pairs = selector_contexts.iter().flat_map(|selector| {
        selector.clauses.iter().flatten().filter_map(|clause| {
            clause.entry.common_incident_edge_ordinal()?;
            let [first, second] = &clause.triplet_edge_slots;
            Some((first.as_slice(), second.as_slice()))
        })
    });
    corroborated_edge_pair_intersection(edge_pairs, shared_edge_sets)
}

fn corroborated_cross_clause_triplet_intersection<'a>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    shared_edge_sets: &(impl Iterator<Item = &'a [i64]> + Clone),
) -> Option<i64> {
    let edge_pairs = selector_contexts
        .iter()
        .filter_map(|selector| {
            let [Some(left), Some(right)] = selector.clauses.as_slice() else {
                return None;
            };
            Some(
                left.triplet_edge_slots
                    .iter()
                    .zip(&right.triplet_edge_slots)
                    .map(|(left, right)| (left.as_slice(), right.as_slice())),
            )
        })
        .flatten();
    corroborated_edge_pair_intersection(edge_pairs, shared_edge_sets)
}

fn corroborated_edge_pair_intersection<'a, 'b>(
    edge_pairs: impl Iterator<Item = (&'a [i64], &'a [i64])> + Clone,
    shared_edge_sets: &(impl Iterator<Item = &'b [i64]> + Clone),
) -> Option<i64> {
    let active_pairs =
        edge_pairs.filter(|(left, right)| left.iter().any(|edge| right.contains(edge)));
    let (first, second) = active_pairs.clone().next()?;
    let mut candidate = None;
    for &edge in first {
        if second.contains(&edge)
            && active_pairs
                .clone()
                .all(|(left, right)| left.contains(&edge) && right.contains(&edge))
            && shared_edge_sets.clone().all(|set| set.contains(&edge))
        {
            if candidate.is_some_and(|selected| selected != edge) {
                return None;
            }
            candidate = Some(edge);
        }
    }
    candidate
}

#[derive(Clone, Copy, PartialEq)]
enum EdgeSetIntersection {
    Disjoint,
    Unique(i64),
    Ambiguous,
}

fn unique_edge_set_intersection<'a>(
    edge_sets: &(impl Iterator<Item = &'a [i64]> + Clone),
) -> EdgeSetIntersection {
    let mut sets = edge_sets.clone();
    let Some(first) = sets.next() else {
        return EdgeSetIntersection::Disjoint;
    };
    let mut candidate = None;
    for &edge in first {
        if edge_sets.clone().all(|set| set.contains(&edge)) {
            if candidate.is_some_and(|selected| selected != edge) {
                return EdgeSetIntersection::Ambiguous;
            }
            candidate = Some(edge);
        }
    }
    candidate.map_or(EdgeSetIntersection::Disjoint, EdgeSetIntersection::Unique)
}

#[derive(Clone, Copy)]
enum SelectorSlots {
    Incidence,
    BoundaryCount,
}

fn corroborated_edge_intersection<'a>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    shared_edge_sets: &(impl Iterator<Item = &'a [i64]> + Clone),
    slots: SelectorSlots,
) -> Option<i64> {
    let mut selectors = selector_contexts.iter();
    let first = selectors.next()?;
    let mut candidate = None;
    for &edge in selector_candidate_edges(first, slots) {
        if !selector_contexts
            .iter()
            .skip(1)
            .all(|selector| selector_candidate_edges(selector, slots).contains(&edge))
            || !shared_edge_sets.clone().all(|set| set.contains(&edge))
        {
            continue;
        }
        if candidate.is_some_and(|selected| selected != edge) {
            return None;
        }
        candidate = Some(edge);
    }
    candidate
}

fn corroborated_edge_candidates<'a>(
    selector_contexts: &[crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext],
    shared_edge_sets: impl IntoIterator<Item = &'a [i64]>,
    slots: SelectorSlots,
) -> Option<Vec<i64>> {
    let mut selectors = selector_contexts.iter();
    let first_selector = selectors.next()?;
    let first = selector_candidate_edges(first_selector, slots);
    if first.is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    for &edge in first {
        candidates.push(edge);
    }
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    for selector in selectors {
        let selector_edges = selector_candidate_edges(selector, slots);
        if selector_edges.is_empty() {
            return None;
        }
        candidates.retain(|candidate| selector_edges.contains(candidate));
        if candidates.is_empty() {
            return None;
        }
    }
    for shared_edges in shared_edge_sets {
        candidates.retain(|candidate| shared_edges.contains(candidate));
        if candidates.is_empty() {
            return None;
        }
    }
    Some(candidates)
}

fn selector_candidate_edges(
    selector: &crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext,
    slots: SelectorSlots,
) -> &[i64] {
    match slots {
        SelectorSlots::BoundaryCount => &selector.boundary_count_matching_edge_slots,
        SelectorSlots::Incidence => &selector.incidence_matching_edge_slots,
    }
}

/// The edges of the edge-treatment `group` read alone, without histories
/// or corner operands.
#[cfg(test)]
pub(in crate::design) fn treatment_edges(
    group: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignEdgeOperand],
    identity_operands: &[DesignEdgeIdentityOperand],
    previous_state_id: Option<i64>,
    treatment_radius: Option<f64>,
) -> Result<GroupEdges, CodecError> {
    crate::test_support::with_decode_context(|ctx| {
        treatment_group(
            group,
            EdgeTreatmentInputs {
                groups,
                operands,
                identity_operands,
                vertex_operands: &[],
                histories: &[],
                previous_state_id,
                treatment_radius,
            },
            None,
            ctx,
            &mut Vec::new(),
        )
    })
}

#[cfg(test)]
mod tests;

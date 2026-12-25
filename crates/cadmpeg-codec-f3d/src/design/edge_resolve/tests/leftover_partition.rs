// SPDX-License-Identifier: Apache-2.0
//! Cross-group partition of one treatment scope's transition edge set.

use super::{group, identity, recipe_edge_operand};
use crate::design::edge_resolve::group_edges::GroupEdges;
use crate::design::edge_resolve::{
    fillet_scope_groups, partition_leftover_treatment_groups, ScopeGroupSelection,
    ScopeTreatmentGroup, ScopeTreatmentInputs,
};
use crate::records::identity::Located;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::{
    DesignEdgeIdentityLayout, DesignEdgeIdentityOperand, DesignEdgeOperand,
};

const RADIUS: f64 = 0.5;
const TRANSITION: [i64; 5] = [101, 102, 103, 104, 105];

/// The complete edges `slots` of state 7.
fn historical(slots: &[i64]) -> GroupEdges {
    GroupEdges::state(7, slots.iter().copied())
}

/// The edges without the mark of an assumption, which the losses state.
fn plain(mut edges: GroupEdges) -> GroupEdges {
    if let GroupEdges::State { inferred, .. } = &mut edges {
        *inferred = false;
    }
    edges
}

fn group_with_members(record_index: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    let mut selection_group = group(record_index, members[0]);
    selection_group
        .try_set_members(
            members
                .iter()
                .map(|&value| Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    selection_group
}

fn transition_identity(record_index: u32, group_record_index: u32) -> DesignEdgeIdentityOperand {
    transition_identity_at(record_index, group_record_index, RADIUS)
}

fn transition_identity_at(
    record_index: u32,
    group_record_index: u32,
    radius: f64,
) -> DesignEdgeIdentityOperand {
    let candidates = TRANSITION.map(|edge| (edge, radius));
    let mut draft = identity(record_index, &candidates).into_draft();
    draft.group_record_index = group_record_index;
    draft.layout = DesignEdgeIdentityLayout::Full;
    draft.asset_id_offset = draft.byte_offset + draft.layout.local_id_offset() + 18;
    draft.context_id_offset = draft.asset_id_offset + 76;
    DesignEdgeIdentityOperand::try_new(draft).unwrap()
}

/// A one-member recipe group 2 and a two-member identity group 3 whose
/// identities carry the five-edge transition set.
struct Scope {
    groups: [DesignConstructionOperandGroup; 2],
    operands: Vec<DesignEdgeOperand>,
    identities: Vec<DesignEdgeIdentityOperand>,
}

fn scope() -> Scope {
    Scope {
        groups: [group(2, 10), group_with_members(3, &[20, 21])],
        operands: vec![recipe_edge_operand(10, &[], &TRANSITION)],
        identities: vec![
            transition_identity(10, 2),
            transition_identity(20, 3),
            transition_identity(21, 3),
        ],
    }
}

fn inputs(scope: &Scope) -> ScopeTreatmentInputs<'_> {
    ScopeTreatmentInputs {
        groups: &scope.groups,
        operands: &scope.operands,
        identity_operands: &scope.identities,
        vertex_operands: &[],
        histories: &[],
        previous_state_id: Some(7),
    }
}

fn scope_groups(scope: &Scope, radii: [Option<f64>; 2]) -> [ScopeTreatmentGroup<'_>; 2] {
    [
        ScopeTreatmentGroup {
            group: Some(&scope.groups[0]),
            radius: radii[0],
        },
        ScopeTreatmentGroup {
            group: Some(&scope.groups[1]),
            radius: radii[1],
        },
    ]
}

fn partition(
    scope: &Scope,
    radii: [Option<f64>; 2],
    selections: &mut [GroupEdges; 2],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut resolved = selections.each_mut().map(|edges| ScopeGroupSelection {
        edges: edges.clone(),
        losses: Vec::new(),
    });
    partition_leftover_treatment_groups(&scope_groups(scope, radii), &mut resolved, inputs(scope));
    let mut losses = Vec::new();
    for (selection, resolved) in selections.iter_mut().zip(resolved) {
        *selection = plain(resolved.edges);
        losses.extend(resolved.losses);
    }
    losses
}

/// The selections and losses of a scope read through the Fillet scope
/// resolution.
fn resolve_scope(scope: &Scope) -> ([GroupEdges; 2], Vec<cadmpeg_ir::report::loss::LossNote>) {
    let resolved = fillet_scope_groups(
        &scope_groups(scope, [Some(RADIUS), Some(RADIUS)]),
        inputs(scope),
    );
    let mut losses = Vec::new();
    let mut selections = Vec::new();
    for selection in resolved {
        let selection = selection.expect("every group is present");
        losses.extend(selection.losses);
        selections.push(plain(selection.edges));
    }
    (selections.try_into().unwrap(), losses)
}

fn leftover_loss(native: &str) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeSelectionLeftoverAssumed.note(format!(
        "Group {native} is read with the assumption that it takes the transition edges that the other groups of its scope do not take."
    ))
}

fn native() -> GroupEdges {
    GroupEdges::Unread
}

#[test]
fn leftover_partition_requires_the_group_radius_on_every_leftover_edge() {
    let scope = scope();
    let mut selections = [historical(&[101]), native()];
    let losses = partition(&scope, [Some(RADIUS), Some(2.0 * RADIUS)], &mut selections);
    assert_eq!(selections[1], native());
    assert!(losses.is_empty());
}

#[test]
fn lost_sibling_group_contributes_its_partial_selection() {
    let mut scope = scope();
    scope.groups[0].lost_edge_references = vec!["f3d:test:lost-edge-reference#1".to_owned()];
    let partial = GroupEdges::State {
        state_id: 7,
        slots: vec![101],
        unresolved: vec!["f3d:test:lost-edge-reference#1".to_owned()],
        inferred: false,
    };
    let mut selections = [partial, native()];
    let losses = partition(&scope, [Some(RADIUS), Some(RADIUS)], &mut selections);
    assert_eq!(selections[1], historical(&[102, 103, 104, 105]));
    assert_eq!(losses, vec![leftover_loss(&scope.groups[1].id)]);
}

/// Two one-member groups whose identities carry the five-edge transition
/// set; the first identity names edge 101 exactly when `exact` holds.
fn one_member_scope(exact: bool) -> Scope {
    let mut first = transition_identity(10, 2);
    first.resolved_edge_slot = exact.then_some(101);
    Scope {
        groups: [group(2, 10), group(3, 20)],
        operands: Vec::new(),
        identities: vec![first, transition_identity(20, 3)],
    }
}

#[test]
fn fillet_scope_gives_the_native_group_the_leftover_of_a_shared_transition() {
    let scope = one_member_scope(true);
    let (selections, losses) = resolve_scope(&scope);
    assert_eq!(
        selections,
        [historical(&[101]), historical(&[102, 103, 104, 105]),]
    );
    assert_eq!(losses, vec![leftover_loss(&scope.groups[1].id)]);
}

#[test]
fn fillet_scope_keeps_a_resolved_face_group_beside_a_lost_sibling_group() {
    let mut scope = scope();
    scope.groups[0].lost_edge_references = vec!["f3d:test:lost-edge-reference#1".to_owned()];
    scope.identities[1].resolved_edge_slots = vec![101, 102, 103];
    scope.identities[2].resolved_edge_slots = vec![103, 104, 105];
    let (selections, losses) = resolve_scope(&scope);
    assert_eq!(selections[0], GroupEdges::Unresolved);
    assert_eq!(selections[1], historical(&TRANSITION));
    assert!(losses.is_empty());
}

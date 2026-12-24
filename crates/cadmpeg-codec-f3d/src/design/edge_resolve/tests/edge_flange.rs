// SPDX-License-Identifier: Apache-2.0
//! `EdgeFlange` members whose recipe prefix stores a nonzero discriminator.

use super::{group, recipe_edge_operand, recipe_reference};
use crate::design::edge_resolve::edge_flange_edges;
use crate::design::edge_resolve::group_edges::{self, GroupEdges};
use crate::loss::F3dLossCode;
use crate::records::identity::Located;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupSelection,
};
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{HashMap, HashSet};

const DISCRIMINATOR: u32 = 0x0400_0200;

/// A member whose one updated boundary edge is `updated` and whose prefix
/// holds one name with `discriminator`. The name joins a face that bounds the
/// changed edges `named`, or no face.
fn member(
    record_index: u32,
    updated: i64,
    discriminator: u32,
    named: Option<&[i64]>,
) -> DesignEdgeOperand {
    let mut operand = recipe_edge_operand(record_index, &[updated, 90], &[]);
    operand.preceding_boundary_edge_slots = vec![updated, 90, 91];
    operand.updated_boundary_edge_slots = vec![updated];
    operand.result_boundary_edge_slots = vec![updated, 92];
    let mut reference = recipe_reference(&[]);
    reference.discriminator = discriminator;
    let faces = named
        .map(|_| crate::ids::brep_face_id(50))
        .into_iter()
        .collect::<Vec<_>>();
    reference.candidate_faces.clone_from(&faces);
    operand.recipe_references = vec![reference];
    operand.recipe_reference_contexts = vec![json::from_value(cadmpeg_core::json!({
        "reference_ordinal": 0,
        "result_faces": faces,
        "result_shared_edge_slots": [],
        "preceding_faces": faces,
        "shared_edge_slots": [],
        "changed_shared_edge_slots": [],
        "changed_reference_edge_slots": named.unwrap_or_default(),
    }))
    .unwrap()];
    operand
}

/// The group 2 with `members`.
fn group_of(members: &[u32]) -> DesignConstructionOperandGroup {
    let mut group = group(2, 10);
    group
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
    group
}

/// The members 10 and 11 of the group 2.
fn two_member_group() -> DesignConstructionOperandGroup {
    group_of(&[10, 11])
}

/// The selection that `group` states for `edges`.
fn bound(
    mut group: DesignConstructionOperandGroup,
    edges: GroupEdges,
    operands: &[DesignEdgeOperand],
) -> DesignGroupSelection {
    let selected = HashMap::from([(group.id.clone(), edges)]);
    group_edges::bind(
        std::slice::from_mut(&mut group),
        &group_edges::BindInputs {
            scopes: &[],
            histories: &[],
            scope_histories: &HashMap::new(),
            selected: &selected,
            operands,
            identities: &[],
            equal_radius_blend_groups: &HashSet::new(),
        },
        &mut Vec::new(),
    );
    group.selected.unwrap()
}

fn select(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignEdgeOperand],
) -> (GroupEdges, Vec<LossNote>) {
    let mut losses = Vec::new();
    let edges = crate::test_support::with_decode_context(|ctx| {
        edge_flange_edges(
            group,
            std::slice::from_ref(group),
            operands,
            &[],
            Some(7),
            ctx,
            &mut losses,
        )
    })
    .unwrap();
    (edges, losses)
}

/// The loss for the member `record_index` that takes its updated edge.
fn assumed(record_index: u32) -> LossNote {
    F3dLossCode::HistoricalEdgeSelectionUpdatedEdgeAssumed.note(format!(
        "Operand f3d:test:edge-operand#{record_index} is read with the assumption that the one boundary edge that the flange updates is the selected edge; the names of its recipe select no edge."
    ))
}

/// The loss for the member `record_index` that takes its updated edge although
/// its names join faces that do not bound it.
fn assumed_against_faces(record_index: u32) -> LossNote {
    F3dLossCode::HistoricalEdgeSelectionUpdatedEdgeAssumed.note(format!(
        "Operand f3d:test:edge-operand#{record_index} is read with the assumption that the one boundary edge that the flange updates is the selected edge; the names of its recipe select no edge, and no face that they join bounds this edge."
    ))
}

/// A member whose one updated boundary edge is `updated` and whose prefix holds
/// no name.
fn nameless(record_index: u32, updated: i64) -> DesignEdgeOperand {
    let mut operand = member(record_index, updated, 0, None);
    operand.recipe_references.clear();
    operand.recipe_reference_contexts.clear();
    operand
}

/// The edges `slots` of state 7 without the member `unresolved`.
fn without(slots: &[i64], unresolved: u32) -> GroupEdges {
    GroupEdges::State {
        state_id: 7,
        slots: slots.to_vec(),
        unresolved: vec![format!("f3d:test:edge-operand#{unresolved}")],
        inferred: false,
    }
}

#[test]
fn names_that_settle_no_edge_leave_the_updated_edge_as_an_assumption() {
    let group = group(2, 10);
    let seventeen = (GroupEdges::state(7, [17]).assumed(), vec![assumed(10)]);
    // The name joins no face, or a face that bounds the updated edge.
    assert_eq!(
        select(&group, &[member(10, 17, DISCRIMINATOR, None)]),
        seventeen
    );
    assert_eq!(
        select(&group, &[member(10, 17, DISCRIMINATOR, Some(&[17, 90]))]),
        seventeen
    );
    // The named face does not bound the updated edge, which the loss states.
    assert_eq!(
        select(&group, &[member(10, 17, DISCRIMINATOR, Some(&[90, 91]))]),
        (
            GroupEdges::state(7, [17]).assumed(),
            vec![assumed_against_faces(10)]
        )
    );
    // A zero discriminator admits no updated edge beside the names.
    assert_eq!(
        select(&group, &[member(10, 17, 0, None)]),
        (GroupEdges::Unread, Vec::new())
    );
}

#[test]
fn a_member_that_its_names_select_keeps_its_edge_beside_an_updated_edge() {
    let group = two_member_group();
    let named = |record_index, slot| {
        let mut operand = member(record_index, 17, DISCRIMINATOR, None);
        operand.resolved_edge_slot = Some(slot);
        operand
    };
    // Only the member that takes its updated edge is an assumption.
    assert_eq!(
        select(
            &group,
            &[named(10, 20), member(11, 18, DISCRIMINATOR, None)]
        ),
        (GroupEdges::state(7, [20, 18]).assumed(), vec![assumed(11)])
    );
    assert_eq!(
        select(
            &group,
            &[
                member(10, 17, DISCRIMINATOR, None),
                member(11, 18, DISCRIMINATOR, None)
            ]
        ),
        (
            GroupEdges::state(7, [17, 18]).assumed(),
            vec![assumed(10), assumed(11)]
        )
    );
    assert_eq!(
        select(&group, &[named(10, 20), named(11, 21)]),
        (GroupEdges::state(7, [20, 21]), Vec::new())
    );
}

#[test]
fn a_member_without_names_keeps_its_updated_edge_beside_a_discriminated_member() {
    let group = two_member_group();
    let mut named = member(10, 17, DISCRIMINATOR, None);
    named.resolved_edge_slot = Some(20);
    // The member without names has no other reading, so it charges nothing.
    assert_eq!(
        select(&group, &[named, nameless(11, 18)]),
        (GroupEdges::state(7, [20, 18]), Vec::new())
    );
    assert_eq!(
        select(
            &group,
            &[member(10, 17, DISCRIMINATOR, None), nameless(11, 18)]
        ),
        (GroupEdges::state(7, [17, 18]).assumed(), vec![assumed(10)])
    );
    assert_eq!(
        select(&group, &[nameless(10, 17), nameless(11, 18)]),
        (GroupEdges::state(7, [17, 18]), Vec::new())
    );
}

#[test]
fn an_edge_that_the_group_assigns_to_discriminated_names_keeps_the_updated_edge_of_the_other() {
    let group = two_member_group();
    // The two edge sets of the first member share the edge 20, and its one
    // updated edge is 17.
    let mut first = member(10, 17, DISCRIMINATOR, Some(&[20, 21]));
    let mut second_set = first.recipe_reference_contexts[0].clone();
    second_set.changed_reference_edge_slots = vec![20, 22];
    first.recipe_reference_contexts.push(second_set);
    assert_eq!(
        select(&group, &[first.clone(), nameless(11, 18)]),
        (GroupEdges::state(7, [20, 18]), Vec::new())
    );
    assert_eq!(
        select(&group, &[first, member(11, 18, DISCRIMINATOR, None)]),
        (GroupEdges::state(7, [20, 18]).assumed(), vec![assumed(11)])
    );
}

#[test]
fn a_member_that_nothing_settles_is_unresolved_beside_the_edge_of_the_other() {
    let group = two_member_group();
    let named = |record_index, discriminator| {
        let mut operand = member(record_index, 17, discriminator, None);
        operand.resolved_edge_slot = Some(20);
        operand
    };
    // Two updated edges settle no edge for the second member.
    let mut ambiguous = member(11, 18, DISCRIMINATOR, None);
    ambiguous.updated_boundary_edge_slots = vec![18, 90];
    assert_eq!(
        select(&group, &[named(10, DISCRIMINATOR), ambiguous]),
        (without(&[20], 11), Vec::new())
    );
    // A member without a discriminator admits no updated edge for the others.
    assert_eq!(
        select(&group, &[named(10, 0), member(11, 18, DISCRIMINATOR, None)]),
        (without(&[20], 11), Vec::new())
    );
    // Two members that select one edge leave none out.
    assert_eq!(
        select(&group, &[named(10, 0), named(11, 0)]),
        (GroupEdges::state(7, [20]), Vec::new())
    );
}

#[test]
fn an_edge_that_the_group_assigns_stays_with_its_member_beside_an_unresolved_one() {
    let group = two_member_group();
    // The two edge sets of the first member share the edge 20.
    let mut first = member(10, 17, 0, Some(&[20, 21]));
    let mut second_set = first.recipe_reference_contexts[0].clone();
    second_set.changed_reference_edge_slots = vec![20, 22];
    first.recipe_reference_contexts.push(second_set);
    let operands = [first, member(11, 18, 0, None)];
    let (edges, losses) = select(&group, &operands);
    assert_eq!((&edges, losses), (&without(&[20], 11), Vec::new()));

    let selected = bound(group, edges, &operands);
    assert_eq!(selected.member_slots, [Some(20), None]);
    assert!(selected.slots.is_empty());
}

#[test]
fn a_common_deleted_edge_set_pairs_no_edge_with_a_member() {
    let group = group_of(&[10, 11, 12]);
    // Two members delete the same two edges, and the third changes none.
    let operands = [
        recipe_edge_operand(10, &[20, 21], &[20, 21]),
        recipe_edge_operand(11, &[20, 21], &[20, 21]),
        recipe_edge_operand(12, &[], &[]),
    ];
    let (edges, losses) = select(&group, &operands);
    assert_eq!(
        (&edges, losses),
        (&GroupEdges::state(7, [20, 21]), Vec::new())
    );

    let selected = bound(group, edges, &operands);
    assert_eq!(selected.slots, [20, 21]);
    assert_eq!(selected.member_slots, [None, None, None]);
}

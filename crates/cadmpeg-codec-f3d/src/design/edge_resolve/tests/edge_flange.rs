// SPDX-License-Identifier: Apache-2.0
//! `EdgeFlange` members whose recipe prefix stores a nonzero discriminator.

use super::{group, recipe_edge_operand, recipe_reference};
use crate::design::edge_resolve::{edge_flange_edges, group_edges::GroupEdges};
use crate::records::identity::Located;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_core::serde_erase::json;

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

fn select(group: &DesignConstructionOperandGroup, operands: &[DesignEdgeOperand]) -> GroupEdges {
    crate::test_support::with_decode_context(|ctx| {
        edge_flange_edges(
            group,
            std::slice::from_ref(group),
            operands,
            &[],
            Some(7),
            ctx,
        )
    })
    .unwrap()
}

#[test]
fn names_that_settle_no_edge_leave_the_updated_edge() {
    let group = group(2, 10);
    let seventeen = GroupEdges::state(7, [17]);
    // The name joins no face, or a face that bounds the updated edge.
    assert_eq!(
        select(&group, &[member(10, 17, 0x0400_0200, None)]),
        seventeen
    );
    assert_eq!(
        select(&group, &[member(10, 17, 0x0400_0200, Some(&[17, 90]))]),
        seventeen
    );
    // The named face does not bound the updated edge.
    assert_eq!(
        select(&group, &[member(10, 17, 0x0400_0200, Some(&[90, 91]))]),
        GroupEdges::Unread
    );
    // A zero discriminator admits no updated edge beside the names.
    assert_eq!(
        select(&group, &[member(10, 17, 0, None)]),
        GroupEdges::Unread
    );
}

#[test]
fn a_member_that_its_names_select_keeps_its_edge_beside_an_updated_edge() {
    let mut group = group(2, 10);
    group
        .try_set_members(
            [10, 11]
                .map(|value| Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .to_vec(),
        )
        .unwrap();
    let named = |discriminator| {
        let mut operand = member(10, 17, discriminator, None);
        operand.resolved_edge_slot = Some(20);
        operand
    };
    assert_eq!(
        select(
            &group,
            &[named(0x0400_0200), member(11, 18, 0x0400_0200, None)]
        ),
        GroupEdges::state(7, [20, 18])
    );
    // A member without a discriminator admits no updated edge for the others.
    assert_eq!(
        select(&group, &[named(0), member(11, 18, 0x0400_0200, None)]),
        GroupEdges::state(7, [20])
    );
}

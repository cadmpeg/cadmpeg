// SPDX-License-Identifier: Apache-2.0

use super::member_slots;
use cadmpeg_core::serde_erase::json;

#[test]
fn a_member_keeps_the_selected_edge_that_it_states() {
    assert_eq!(
        member_slots(&[Some(7), Some(9)], &[7, 8], true),
        [Some(7), None]
    );
}

/// The order of the members does not give the edges that are left over.
#[test]
fn an_edge_that_no_member_states_belongs_to_the_set() {
    assert_eq!(
        member_slots(&[Some(7), None, None], &[7, 8], true),
        [Some(7), None, None]
    );
    assert_eq!(
        member_slots(&[None, None, None, None], &[7, 9, 8], true),
        [None, None, None, None]
    );
}

#[test]
fn one_member_takes_one_selected_edge() {
    assert_eq!(member_slots(&[None], &[8], true), [Some(8)]);
    assert_eq!(member_slots(&[None], &[8, 9], true), [None]);
    assert_eq!(member_slots(&[None], &[8], false), [None]);
}

#[test]
fn equal_radius_blend_edges_fill_only_the_unresolved_member_positions() {
    assert_eq!(
        super::clause_member_slots(
            &[None, Some(7), None, Some(3)],
            &[&[], &[], &[], &[]],
            &[9, 3, 5, 7]
        ),
        Some((vec![Some(5), Some(7), Some(9), Some(3)], false))
    );
}

#[test]
fn blend_member_order_requires_a_bijection_with_the_edge_set() {
    for (members, slots) in [
        (vec![Some(3), None, None], vec![3, 5]),
        (vec![Some(3), None], vec![3, 5, 7]),
        (vec![Some(3), Some(3), None], vec![3, 5, 7]),
        (vec![Some(3), None], vec![3, 3]),
        (vec![Some(9), None], vec![3, 5]),
        (vec![Some(3), Some(5)], vec![3, 5]),
    ] {
        let clauses = vec![&[][..]; members.len()];
        assert_eq!(super::clause_member_slots(&members, &clauses, &slots), None);
    }
}

#[test]
fn endpoint_clauses_give_the_one_assignment_of_the_blend_edges() {
    use super::clause_member_slots;
    for (members, clauses, slots, expected) in [
        // Each clause names its own edge, against the slot order.
        (
            vec![None, None, None],
            vec![&[9][..], &[3], &[5]],
            vec![3, 5, 9],
            Some((vec![Some(9), Some(3), Some(5)], true)),
        ),
        // The free edges of one member follow from those of the others.
        (
            vec![None, None, None],
            vec![&[3, 5][..], &[5], &[]],
            vec![3, 5, 9],
            Some((vec![Some(3), Some(5), Some(9)], true)),
        ),
        // One edge is left for one member that has no clause evidence.
        (
            vec![Some(5), None],
            vec![&[][..], &[]],
            vec![3, 5],
            Some((vec![Some(5), Some(3)], true)),
        ),
        // Two members can exchange their edges.
        (
            vec![None, None, None],
            vec![&[3, 5][..], &[3, 5], &[9]],
            vec![3, 5, 9],
            Some((vec![Some(3), Some(5), Some(9)], false)),
        ),
        // The clause edge of a member is not an edge of the group.
        (vec![None, None], vec![&[3][..], &[7]], vec![3, 5], None),
        // Two members bind the same single edge.
        (vec![None, None], vec![&[3][..], &[3]], vec![3, 5], None),
    ] {
        assert_eq!(
            clause_member_slots(&members, &clauses, &slots),
            expected,
            "{members:?} {clauses:?}"
        );
    }
}

#[test]
fn the_assumed_member_order_keeps_to_the_edges_of_each_clause() {
    assert_eq!(
        super::clause_member_slots(
            &[None, None, None, None],
            &[&[5, 9], &[3, 7], &[3, 7], &[5, 9]],
            &[3, 5, 7, 9]
        ),
        Some((vec![Some(5), Some(3), Some(7), Some(9)], false))
    );
    assert_eq!(
        super::clause_member_slots(&[None, None], &[&[3], &[3]], &[3, 5]),
        None
    );
}

/// The first member takes the first edge that it allows, and the third then
/// has none, so the first one gives it up.
#[test]
fn a_member_gives_up_the_edge_that_a_later_member_needs() {
    let (bound, only) = super::clause_member_slots(
        &[None, None, None],
        &[&[1, 3], &[1, 2], &[1, 2]],
        &[1, 2, 3],
    )
    .unwrap();
    assert!(!only);
    assert_eq!(bound[0], Some(3));
    assert!([[Some(1), Some(2)], [Some(2), Some(1)]].contains(&[bound[1], bound[2]]));
}

#[test]
fn only_a_blend_proven_group_assumes_member_order_and_charges_a_loss() {
    use super::{bind, BindInputs, GroupEdges};
    use crate::records::topology::construction::DesignConstructionOperandGroup;
    let group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:group-2",
        "scope_record_index": 1, "scope_reference_ordinal": 0,
        "record_index": 2, "byte_offset": 0, "class_tag": "300",
        "members": [10, 11], "member_offsets": [0, 11],
        "frame": {
            "layout": "counted", "member_count_offset": 0,
            "identity_record_index": 9, "identity_record_offset": 0,
            "opaque_index": 1, "opaque_index_offset": 18,
            "opaque_scalar": 1.0, "opaque_scalar_offset": 22, "variant": false
        },
        "role": 0x10_0000_0000u64, "role_offset": 0,
        "paired_class_tag": "258", "paired_byte_offset": 0
    }))
    .expect("synthetic group");
    let selected = [(group.id.clone(), GroupEdges::state(4, [7, 5]))].into();
    for eligible in [false, true] {
        let allowed = if eligible {
            [group.id.clone()].into()
        } else {
            std::collections::HashSet::new()
        };
        let mut groups = [group.clone()];
        let mut losses = Vec::new();
        let scope_histories = std::collections::HashMap::default();
        bind(
            &mut groups,
            &BindInputs {
                scopes: &[],
                histories: &[],
                scope_histories: &scope_histories,
                selected: &selected,
                operands: &[],
                identities: &[],
                equal_radius_blend_groups: &allowed,
            },
            &mut losses,
        );
        let bound = groups[0].selected.as_ref().expect("selection");
        assert_eq!(bound.slots, [7, 5]);
        if eligible {
            assert_eq!(bound.member_slots, [Some(5), Some(7)]);
            assert!(bound.inferred);
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code.local_code(),
                "feature.fillet-member-edge-order-assumed"
            );
        } else {
            assert_eq!(bound.member_slots, [None, None]);
            assert!(!bound.inferred);
            assert!(losses.is_empty());
        }
    }
}

// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_core::serde_erase::json;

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
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
    let group: DesignConstructionOperandGroup =
        json::from_value(crate::test_support::history::operand_group_with(
            "f3d:test:group-2",
            1,
            &[10, 11],
            &cadmpeg_core::json!({
                    "record_index": 2,
                    "class_tag": "300",
                    "frame": {
                "layout": "counted", "member_count_offset": 0,
                "identity_record_index": 9, "identity_record_offset": 0,
                "opaque_index": 1, "opaque_index_offset": 18,
                "opaque_scalar": 1.0, "opaque_scalar_offset": 22, "variant": false
            },
                    "paired_class_tag": "258",
                    "paired_byte_offset": 0,
                }),
        ))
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
        let scope_histories = ScopeHistories::default();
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

// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_members::ScopeGroups;
use cadmpeg_core::serde_erase::json;

#[test]
fn fixed_fillet_unassigned_groups_emit_one_scope_loss() {
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#10", DesignFeatureKind::Fillet, 10)
            .unwrap();
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("Fillet fixture");
    };
    slot.fixed = Some(
        json::from_value(cadmpeg_core::json!({"groups": [{
            "radii": [0.2], "radius_offsets": [2020], "radius_record_indexes": [202]
        }]}))
        .unwrap(),
    );
    let first: DesignConstructionOperandGroup =
        json::from_value(crate::test_support::history::operand_group_with(
            "f3d:test:group#100",
            10,
            &[101],
            &cadmpeg_core::json!({
                "record_index": 100,
                "class_tag": "277",
                "member_offsets": [26],
                "role": 0x0000_0008_0000_0000_u64,
                "role_offset": 40,
                "paired_class_tag": "258",
                "paired_byte_offset": 80,
                "frame": {"member_count_offset": 21, "opaque_index": 1,
                "opaque_index_offset": 58, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 62, "variant": false},
            }),
        ))
        .unwrap();
    assert!(super::super::fillets::fixed_fillet_assignment_losses(
        std::slice::from_ref(&scope),
        std::slice::from_ref(&first),
        &[],
    )
    .is_empty());
    let mut second = first.clone();
    second.record_index = 102;
    second.id = "f3d:test:group#102".into();
    let losses =
        super::super::fillets::fixed_fillet_assignment_losses(&[scope], &[first, second], &[]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.fixed-fillet-assignment-native"
    );
}

#[test]
fn fixed_fillet_laws_pair_with_the_edge_groups_and_not_with_all_groups() {
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#10", DesignFeatureKind::Fillet, 10)
            .unwrap();
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("Fillet fixture");
    };
    let lane = |record: u32| {
        cadmpeg_core::json!({
            "radii": [0.2], "radius_offsets": [u64::from(record) * 10],
            "radius_record_indexes": [record]
        })
    };
    slot.fixed =
        Some(json::from_value(cadmpeg_core::json!({"groups": [lane(202), lane(203)]})).unwrap());
    let group = |ordinal: u32, role: u64| -> DesignConstructionOperandGroup {
        let record = 100 + 2 * ordinal;
        json::from_value(crate::test_support::history::operand_group_with(
            &format!("f3d:test:group#{record}"),
            10,
            &[record + 1],
            &cadmpeg_core::json!({
                "record_index": record,
                "scope_reference_ordinal": ordinal,
                "class_tag": "277",
                "member_offsets": [26],
                "role": role,
                "role_offset": 40,
                "paired_class_tag": "258",
                "paired_byte_offset": 80,
                "frame": {"member_count_offset": 21, "opaque_index": 1,
                "opaque_index_offset": 58, "opaque_scalar": 0.0,
                "opaque_scalar_offset": 62, "variant": false},
            }),
        ))
        .unwrap()
    };
    let (edge, face) = (0x0000_0008_0000_0000, 0x0000_0010_0000_0000);
    let edges = [101, 103]
        .map(|member| (Some("f3d:test"), 10, member))
        .into_iter()
        .collect();
    let unresolved = |groups: &[DesignConstructionOperandGroup]| {
        super::super::fillets::fixed_fillet_assignment_is_unresolved(
            &scope,
            &ScopeGroups::of(groups),
            &edges,
        )
    };
    assert!(!unresolved(&[
        group(0, edge),
        group(1, edge),
        group(2, face)
    ]));
    assert!(unresolved(&[group(0, edge), group(3, face)]));
}

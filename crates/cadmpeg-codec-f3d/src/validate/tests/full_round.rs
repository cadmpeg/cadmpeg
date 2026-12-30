// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

fn fillet_native() -> cadmpeg_f3d_native::native::F3dNative {
    use cadmpeg_f3d_native::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    let mut native = super::construction_group::native(true, false);
    native.design_parameter_scopes.clear();
    native.design_parameter_scopes.push(
        DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Fillet,
            10,
        )
        .unwrap(),
    );
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
    native
}

/// The Fillet fixture whose prefix lists one full round of `group` with `member`.
fn full_round_native(group: u32, member: u32) -> cadmpeg_f3d_native::native::F3dNative {
    use cadmpeg_f3d_native::records::{
        feature::{full_round::DesignFullRoundList, scope::DesignScopePayloadMut},
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    let face = |record_index: u32| {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": 0,
            "recipe_record_index": record_index - 1,
            "parameters": [0.0, 0.0],
            "point": [0.0, 0.0, 0.0]
        })
    };
    let list: DesignFullRoundList = json::from_value(cadmpeg_core::json!({"rounds": [{
        "record_index": 99,
        "byte_offset": 0,
        "group_record_index": group,
        "selection": {
            "record_index": member,
            "byte_offset": 0,
            "asset_id": "00000000-0000-0000-0000-00000000000a",
            "context_id": "00000000-0000-0000-0000-00000000000b",
            "identity_record_indices": [],
            "tail_record_index": 1,
            "tail_word": 0,
            "tail_scalar": 0.0,
            "center": face(member + 4),
            "sides": [face(member + 6), face(member + 8)]
        }
    }]}))
    .unwrap();
    let mut native = fillet_native();
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A);
    let DesignScopePayloadMut::Fillet(slot) = native.design_parameter_scopes[0].payload_mut()
    else {
        panic!("fillet scope")
    };
    slot.full_rounds = Some(list);
    native
}

#[test]
fn a_full_round_names_the_one_member_of_its_face_group() {
    use cadmpeg_f3d_native::records::topology::{
        construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
    };
    let findings = |native: &cadmpeg_f3d_native::native::F3dNative| {
        super::findings_of(native, |ctx, findings| {
            super::super::fillets::validate_fillet_operand_groups(
                ctx,
                findings,
                &std::collections::HashSet::new(),
            );
        })
        .len()
    };
    assert_eq!(findings(&full_round_native(100, 101)), 0);
    assert_eq!(findings(&full_round_native(100, 102)), 1);
    assert_eq!(findings(&full_round_native(110, 111)), 0);
    let mut other_role = full_round_native(100, 101);
    other_role.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
    assert_eq!(findings(&other_role), 1);
}

#[test]
fn a_full_round_member_is_an_exact_typed_member_of_its_group() {
    for (group, member, expected) in [(100, 101, 0), (100, 102, 1), (110, 111, 0)] {
        let native = full_round_native(group, member);
        let findings = super::findings_of(&native, |ctx, findings| {
            super::super::operand_groups::validate_operand_group_carriers(
                ctx,
                findings,
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new(),
            );
        });
        assert_eq!(findings.len(), expected, "group {group}, member {member}");
    }
}

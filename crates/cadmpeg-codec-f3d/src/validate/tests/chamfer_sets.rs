// SPDX-License-Identifier: Apache-2.0
#[test]
fn chamfer_sets_name_scope_members_and_owners_of_their_namespace() {
    use crate::records::feature::chamfer_set::{
        DesignChamferCornerType, DesignChamferSet, DesignChamferSetList, DesignChamferSetListForm,
        DesignChamferSetSpec,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    let findings = |spec: DesignChamferSetSpec,
                    group_member: bool,
                    sets: usize,
                    list_entries: u32| {
        let mut native = super::fillet_group::radius_native(true);
        native.design_parameter_scopes[0] = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Chamfer,
            10,
        );
        super::fillet_group::add_radius_parameter(&mut native, 205, "Distance", 2.0, Some("mm"));
        super::fillet_group::add_radius_parameter(&mut native, 207, "Distance 1", 2.0, Some("mm"));
        super::fillet_group::add_radius_parameter(
            &mut native,
            209,
            "rightDistance",
            3.0,
            Some("mm"),
        );
        if group_member {
            crate::design::test_support::name_scope_references(
                &mut native.design_parameter_scopes[0],
                [100],
            );
        }
        let DesignScopePayloadMut::Chamfer(slot) = native.design_parameter_scopes[0].payload_mut()
        else {
            panic!("Chamfer fixture");
        };
        slot.sets = Some(DesignChamferSetList {
            form: DesignChamferSetListForm::Current,
            corner_type: DesignChamferCornerType::Chamfer,
            entry_keys: (1..=u64::from(list_entries)).collect(),
            sets: vec![
                DesignChamferSet {
                    record_index: 11,
                    byte_offset: 500,
                    frame_length: 83,
                    group_record_index: 100,
                    face_group_record_index: None,
                    spec,
                    auxiliary_record_index: 12,
                    entry_count: 1,
                    tangent_chain: true,
                    distance_reversed: false,
                };
                sets
            ],
        });
        crate::test_support::with_decode_context(|service_ctx| {
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::validation_ctx(&ir, &native, service_ctx);
            let mut findings = Vec::new();
            super::super::chamfer_sets::validate(&ctx, &mut findings);
            findings.len()
        })
    };
    let equal = |distance_owner_record_index| DesignChamferSetSpec::EqualDistance {
        distance_owner_record_index,
    };
    assert_eq!(findings(equal(204), true, 1, 1), 0);
    assert_eq!(findings(equal(204), false, 1, 1), 1);
    assert_eq!(findings(equal(204), true, 2, 2), 1);
    assert_eq!(findings(equal(200), true, 1, 1), 1);
    assert_eq!(findings(equal(999), true, 1, 1), 1);
    let mixed = DesignChamferSetSpec::TwoDistances {
        first_owner_record_index: 206,
        second_owner_record_index: 208,
    };
    assert_eq!(findings(mixed, true, 1, 1), 1);
    assert_eq!(findings(equal(204), true, 1, 2), 1);
}

#[test]
fn a_chamfer_set_with_a_face_group_names_a_role_0x08_edge_group_and_a_role_0x10_face_group() {
    use crate::records::feature::chamfer_set::{
        DesignChamferCornerType, DesignChamferSet, DesignChamferSetList, DesignChamferSetListForm,
        DesignChamferSetSpec,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;
    use crate::test_support::extrusion::group;
    let findings = |edge_role: DesignOperandRole, face_role: DesignOperandRole| {
        let mut native = super::fillet_group::radius_native(true);
        native.design_parameter_scopes[0] = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Chamfer,
            10,
        );
        super::fillet_group::add_radius_parameter(&mut native, 205, "Distance", 2.0, Some("mm"));
        crate::design::test_support::name_scope_references(
            &mut native.design_parameter_scopes[0],
            [100, 101],
        );
        native.design_construction_operand_groups = vec![
            group(
                10,
                100,
                &[110],
                DesignConstructionOperandRole::Other(edge_role),
            ),
            group(
                10,
                101,
                &[111],
                DesignConstructionOperandRole::Other(face_role),
            ),
        ];
        let DesignScopePayloadMut::Chamfer(slot) = native.design_parameter_scopes[0].payload_mut()
        else {
            panic!("Chamfer fixture");
        };
        slot.sets = Some(DesignChamferSetList {
            form: DesignChamferSetListForm::Current,
            corner_type: DesignChamferCornerType::Chamfer,
            entry_keys: vec![1],
            sets: vec![DesignChamferSet {
                record_index: 11,
                byte_offset: 500,
                frame_length: 93,
                group_record_index: 100,
                face_group_record_index: Some(101),
                spec: DesignChamferSetSpec::EqualDistance {
                    distance_owner_record_index: 204,
                },
                auxiliary_record_index: 12,
                entry_count: 1,
                tangent_chain: true,
                distance_reversed: false,
            }],
        });
        crate::test_support::with_decode_context(|service_ctx| {
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::validation_ctx(&ir, &native, service_ctx);
            let mut findings = Vec::new();
            super::super::chamfer_sets::validate(&ctx, &mut findings);
            findings.len()
        })
    };
    assert_eq!(
        findings(DesignOperandRole::BODIES_B, DesignOperandRole::ROLE_0X10),
        0
    );
    assert_eq!(
        findings(DesignOperandRole::ROLE_0X10, DesignOperandRole::BODIES_B),
        1
    );
    assert_eq!(
        findings(DesignOperandRole::BODIES_B, DesignOperandRole::BODIES_B),
        1
    );
}

#[test]
fn a_chamfer_specification_names_groups_of_its_scope() {
    use crate::records::feature::chamfer_set::{DesignChamferSetSpec, DesignChamferSpecification};
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    let findings = |group_record_indices: Vec<u32>| {
        let mut native = super::fillet_group::radius_native(true);
        native.design_parameter_scopes[0] = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Chamfer,
            10,
        );
        let scope = &mut native.design_parameter_scopes[0];
        crate::design::test_support::name_scope_references(scope, [100]);
        let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
            panic!("Chamfer fixture");
        };
        slot.specification = Some(DesignChamferSpecification {
            spec: DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index: 204,
            },
            group_record_indices,
        });
        crate::test_support::with_decode_context(|service_ctx| {
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let ctx = super::validation_ctx(&ir, &native, service_ctx);
            let mut findings = Vec::new();
            super::super::chamfer_sets::validate(&ctx, &mut findings);
            findings.len()
        })
    };
    assert_eq!(findings(vec![100]), 0);
    assert_eq!(findings(vec![101]), 1);
    assert_eq!(findings(vec![100, 100]), 1);
    assert_eq!(findings(Vec::new()), 1);
}

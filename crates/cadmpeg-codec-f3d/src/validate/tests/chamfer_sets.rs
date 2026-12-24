// SPDX-License-Identifier: Apache-2.0
#[test]
fn chamfer_sets_name_scope_members_and_owners_of_their_namespace() {
    use crate::records::feature::chamfer_set::{
        DesignChamferCornerType, DesignChamferSet, DesignChamferSetList, DesignChamferSetSpec,
    };
    use crate::records::feature::fixed_parameters::{
        DesignFixedChamferDistance, DesignFixedChamferParameters,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    let findings_with = |spec: DesignChamferSetSpec,
                         group_member: bool,
                         sets: usize,
                         list_entries: u32,
                         face_only: bool,
                         lane: Option<u32>| {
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
        slot.fixed = lane.map(|record_index| DesignFixedChamferParameters::EqualDistance {
            distance: DesignFixedChamferDistance {
                value: cadmpeg_ir::scalar::PositiveReal::new(0.2).unwrap(),
                record_index,
                value_offset: 0,
            },
        });
        slot.sets = Some(DesignChamferSetList {
            flag: true,
            corner_type: DesignChamferCornerType::Chamfer,
            entry_keys: (1..=u64::from(list_entries)).collect(),
            sets: vec![
                DesignChamferSet {
                    record_index: 11,
                    byte_offset: 500,
                    frame_length: 83,
                    group_record_index: (!face_only).then_some(100),
                    face_group_record_index: face_only.then_some(100),
                    spec,
                    auxiliary_record_index: 12,
                    entry_count: u32::from(list_entries != 0),
                    tangent_chain: true,
                    distance_reversed: Some(false),
                    no_result: false,
                    rolled_back: false,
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
    let findings_of = |spec, group_member, sets, list_entries, face_only| {
        findings_with(spec, group_member, sets, list_entries, face_only, None)
    };
    let findings = |spec, group_member, sets, list_entries| {
        findings_of(spec, group_member, sets, list_entries, false)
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
    assert_eq!(findings(equal(204), true, 1, 0), 0);
    assert_eq!(findings_of(equal(204), true, 1, 1, true), 0);
    assert_eq!(findings_of(equal(204), false, 1, 1, true), 1);
    assert_eq!(findings_with(equal(999), true, 1, 1, false, Some(999)), 0);
    assert_eq!(findings_with(equal(999), true, 1, 1, false, Some(998)), 0);
    assert_eq!(findings_with(equal(200), true, 1, 1, false, Some(998)), 1);
}

#[test]
fn a_chamfer_set_with_a_face_group_names_a_role_0x08_edge_group_and_a_role_0x10_face_group() {
    use crate::records::feature::chamfer_set::{
        DesignChamferCornerType, DesignChamferSet, DesignChamferSetList, DesignChamferSetSpec,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;
    use crate::test_support::extrusion::group;
    let findings_of = |spec: DesignChamferSetSpec,
                       edge_role: DesignOperandRole,
                       face_role: DesignOperandRole,
                       frame_length: u64| {
        let mut native = super::fillet_group::radius_native(true);
        native.design_parameter_scopes[0] = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Chamfer,
            10,
        );
        super::fillet_group::add_radius_parameter(&mut native, 205, "Distance", 2.0, Some("mm"));
        super::fillet_group::add_radius_parameter(&mut native, 207, "Distance 1", 2.0, Some("mm"));
        super::fillet_group::add_radius_parameter(&mut native, 209, "Distance 2", 3.0, Some("mm"));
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
            flag: true,
            corner_type: DesignChamferCornerType::Chamfer,
            entry_keys: vec![1],
            sets: vec![DesignChamferSet {
                record_index: 11,
                byte_offset: 500,
                frame_length,
                group_record_index: Some(100),
                face_group_record_index: Some(101),
                spec,
                auxiliary_record_index: 12,
                entry_count: 1,
                tangent_chain: true,
                distance_reversed: Some(false),
                no_result: false,
                rolled_back: false,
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
    let equal = DesignChamferSetSpec::EqualDistance {
        distance_owner_record_index: 204,
    };
    let findings = |edge_role, face_role| findings_of(equal, edge_role, face_role, 93);
    let two = DesignChamferSetSpec::TwoDistances {
        first_owner_record_index: 206,
        second_owner_record_index: 208,
    };
    let (edges, faces) = (DesignOperandRole::BODIES_B, DesignOperandRole::ROLE_0X10);
    assert_eq!(findings_of(two, edges, faces, 93), 0);
    assert_eq!(findings_of(two, faces, edges, 93), 0);
    assert_eq!(findings_of(two, edges, edges, 93), 1);
    assert_eq!(findings_of(equal, faces, edges, 92), 0);
    assert_eq!(findings_of(equal, edges, edges, 92), 1);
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
fn a_chamfer_specification_names_the_group_and_the_owners_of_its_scope() {
    use crate::records::feature::chamfer_set::{DesignChamferSetSpec, DesignChamferSpecification};
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    let findings = |group_record_index: u32, spec: DesignChamferSetSpec| {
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
            spec,
            group_record_index,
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
    assert_eq!(findings(100, equal(200)), 0);
    assert_eq!(findings(101, equal(200)), 1);
    assert_eq!(findings(100, equal(204)), 1);
    let outside = DesignChamferSetSpec::TwoDistances {
        first_owner_record_index: 200,
        second_owner_record_index: 204,
    };
    assert_eq!(findings(100, outside), 1);
}

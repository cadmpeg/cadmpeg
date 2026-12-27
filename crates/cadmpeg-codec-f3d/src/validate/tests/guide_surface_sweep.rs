// SPDX-License-Identifier: Apache-2.0
//! Validation of guide-surface sweep operand roles across operation kinds.

use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignSweepConstruction;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut, DesignSweepScope,
};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;

use crate::validate::path_features::validate_path_feature_operand_roles;

fn group(
    record_index: u32,
    role: DesignOperandRole,
    members: &[u32],
) -> DesignConstructionOperandGroup {
    let mut group: DesignConstructionOperandGroup =
        json::from_value(crate::test_support::history::operand_group_wire(
            &format!("f3d:Design/BulkStream.dat:group#{record_index}"),
            10,
            members,
        ))
        .unwrap();
    group.operand_role = DesignConstructionOperandRole::Numeric(role);
    group
}

#[test]
fn guide_surface_sweep_accepts_body_group_for_join_cut_and_intersect() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    for operation in [
        DesignExtrudeOperation::NewBody,
        DesignExtrudeOperation::Join,
        DesignExtrudeOperation::Cut,
        DesignExtrudeOperation::Intersect,
    ] {
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Sweep,
            10,
        )
        .unwrap();
        let profile = DesignSketchProfileOperand::try_new_fixture(
            20,
            0,
            "f3d:Design/BulkStream.dat:sketch-profile#20",
        )
        .unwrap();
        let DesignScopePayloadMut::Sweep(payload) = scope.payload_mut() else {
            panic!("Sweep scope");
        };
        *payload = Some(DesignSweepScope {
            sweep_profile: Some(profile),
            construction: Some(DesignSweepConstruction {
                operation,
                operation_offset: 25,
                values: vec![
                    cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                    cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                ],
                record_indexes: vec![50, 51],
                value_offsets: vec![200, 220],
                orientation: None,
                chain_selection: None,
                solid_flag: None,
                profile_scaling: None,
            }),
            ..Default::default()
        });
        scope
            .try_edit(|draft| {
                draft.byte_offset = 0;
                draft.frame_length = 100;
                draft.paired_byte_offset = 100;
                draft.reference_members = ReferenceRun::unlocated(vec![11, 12, 13, 14, 15]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
            json::from_value(json!({
                "id": "f3d:Design/BulkStream.dat:entity-selection#30",
                "scope_record_index": 10,
                "group_record_index": 13,
                "record_index": 30,
                "selection_byte_offset": 0,
                "primary_identity": 1,
                "primary_identity_offset": 0,
                "secondary_identity": 0,
                "secondary_identity_offset": 0,
                "serialization_form": "standard",
            }))
            .unwrap();
        let mut groups = vec![
            group(11, DesignOperandRole::ROLE_0X5, &[40]),
            group(12, DesignOperandRole::PROFILE, &[20]),
            group(13, DesignOperandRole::PROFILE, &[30]),
            group(14, DesignOperandRole::FACES, &[41]),
        ];
        if operation != DesignExtrudeOperation::NewBody {
            groups.push(group(15, DesignOperandRole::BODIES_A, &[42]));
        }
        let native = F3dNative {
            design_parameter_scopes: vec![scope],
            design_construction_operand_groups: groups,
            design_entity_selection_operands: vec![operand],
            ..Default::default()
        };
        let mut findings = Vec::new();
        crate::test_support::with_decode_context(|service_ctx| {
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                service_ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            validate_path_feature_operand_roles(&ctx, &mut findings);
        });
        assert!(
            findings.is_empty(),
            "unexpected findings for {operation:?}: {findings:?}"
        );
    }
}

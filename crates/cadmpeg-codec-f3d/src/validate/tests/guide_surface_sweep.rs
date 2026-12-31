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
use cadmpeg_ir::report::check::{Check, Finding};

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
    group.record_index = record_index;
    group.operand_role = DesignConstructionOperandRole::Other(role);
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
        let profile = crate::test_support::history::sketch_profile_operand(20);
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
                draft.frame_length = 200;
                draft.paired_byte_offset = 200;
                draft.reference_count_offset = 9;
                draft.reference_members = ReferenceRun::unlocated(vec![11, 12, 13, 14, 15]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let operand: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
            json::from_value(cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:entity-selection#30",
                "scope_record_index": 10,
                "group_record_index": 13,
                "group_member_ordinal": 0,
                "record_index": 30,
                "byte_offset": 3000,
                "class_tag": "284",
                "asset_id": "00000000-0000-0000-0000-000000000001",
                "asset_id_offset": 3040,
                "context_id": "00000000-0000-0000-0000-000000000002",
                "context_id_offset": 3120,
                "identity_record_index": 32,
                "identity_record_offset": 3200,
                "primary_identity": 1,
                "primary_identity_offset": 3221,
                "next_record_index": 33,
                "next_byte_offset": 3229,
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

/// The findings of both operand checks on a Sweep that stores carrier 20.
fn guideless_sweep_findings(
    profile_member: Option<u32>,
    unclosed: Vec<u32>,
    path_construction: bool,
) -> Vec<Finding> {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::Sweep,
        10,
    )
    .unwrap();
    let profile = crate::test_support::history::sketch_profile_operand(20);
    let DesignScopePayloadMut::Sweep(payload) = scope.payload_mut() else {
        panic!("Sweep scope");
    };
    *payload = Some(DesignSweepScope {
        sweep_profile: Some(profile),
        construction: path_construction.then(|| DesignSweepConstruction {
            operation: DesignExtrudeOperation::NewBody,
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
            draft.frame_length = 200;
            draft.paired_byte_offset = 200;
            draft.reference_count_offset = 9;
            draft.reference_members = ReferenceRun::unlocated(vec![11, 12]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
            draft.unclosed_construction_operand_groups = unclosed;
        })
        .unwrap();
    let groups = [group(11, DesignOperandRole::ROLE_0X5, &[40])]
        .into_iter()
        .chain(profile_member.map(|member| group(12, DesignOperandRole::PROFILE, &[member])))
        .collect();
    let native = F3dNative {
        design_parameter_scopes: vec![scope],
        design_construction_operand_groups: groups,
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
        super::super::extrude_operands::validate_extrude_parameter_operands(&ctx, &mut findings);
        validate_path_feature_operand_roles(&ctx, &mut findings);
    });
    findings
}

#[test]
fn sweep_profile_mismatch_emits_native_links_finding() {
    for path_construction in [true, false] {
        let findings = guideless_sweep_findings(Some(99), Vec::new(), path_construction);
        assert!(
            findings
                .iter()
                .any(|finding| finding.check == Check::NativeLinks),
            "{path_construction}: {findings:?}"
        );
    }
}

#[test]
fn a_sweep_whose_profile_group_does_not_close_has_no_profile_conflict() {
    let findings = guideless_sweep_findings(None, vec![12], true);
    assert!(findings.is_empty(), "{findings:?}");
}

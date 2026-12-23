// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn draft_edge_groups_require_an_explicit_parting_tool_or_fixed_edge_reference() {
    use crate::records::{
        feature::{
            direct_face::{DesignDraftFlags, DesignDraftOperation, DesignDraftParting},
            scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut},
        },
        identity::{Located, ReferenceRun},
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for (tool, fixed, expected) in [
            (999, None, false),
            (100, None, true),
            (999, Some(100), true),
        ] {
            let mut data = native(true, false);
            let mut scope = DesignParameterScope::empty(
                &data.design_parameter_scopes[0].id,
                DesignFeatureKind::Draft,
                10,
            );
            scope
                .try_edit(|draft| {
                    draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
                    draft.layout_fixture_references();
                    draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                    draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                    draft.layout_fixture_tail();
                })
                .unwrap();
            if let DesignScopePayloadMut::Draft(operation) = scope.payload_mut() {
                *operation = Some(DesignDraftOperation {
                    angle: cadmpeg_ir::scalar::Angle::ZERO,
                    angle_record_index: 90,
                    angle_offset: 500,
                    opposite_angle_record_index: 91,
                    opposite_angle_offset: 600,
                    opposite_angle: Some(cadmpeg_ir::scalar::Angle::ZERO),
                    flags: Some(DesignDraftFlags {
                        parting: Some(DesignDraftParting {
                            form: 3,
                            mode: 1,
                            prefix_scalars: [cadmpeg_ir::scalar::FiniteReal::new(0.5).unwrap(); 2],
                            boundary_flag: false,
                            fixed_edges: fixed.map(|value| Located { value, offset: 74 }),
                            pull: Located {
                                value: 120,
                                offset: if fixed.is_some() { 85 } else { 75 },
                            },
                            tool: Located {
                                value: tool,
                                offset: if fixed.is_some() { 96 } else { 86 },
                            },
                            faces: Located {
                                value: 130,
                                offset: if fixed.is_some() { 111 } else { 101 },
                            },
                        }),
                        ..Default::default()
                    }),
                });
            }
            data.design_parameter_scopes[0] = scope;
            data.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_B);
            let ctx = super::super::Ctx::new(
                &ir,
                &data,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.is_empty(), expected, "tool={tool} fixed={fixed:?}");
        }
    });
}

pub(super) fn native(valid: bool, duplicate: bool) -> crate::native::F3dNative {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        identity::{Located, ReferenceRun},
        topology::construction::{
            DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
            DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
            DesignConstructionOperandRole,
        },
    };
    let stream = "f3d:Design/BulkStream.dat";
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#10"),
        DesignFeatureKind::Hole,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let group = DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: format!("{stream}:design-construction-operand-group#100"),
        scope_record_index: 10,
        scope_reference_ordinal: 0,
        record_index: 100,
        byte_offset: 1_000,
        class_tag: "277".to_owned().try_into().unwrap(),
        members: vec![Located {
            value: 101,
            offset: 1_026,
        }],
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 1_021,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 1_058,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 1_062,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(
            crate::records::topology::extrude_selection::DesignOperandRole::BODIES_A,
        ),
        role_offset: 1_040,
        paired_class_tag: "258".to_owned().try_into().unwrap(),
        paired_byte_offset: 1_080,
    })
    .unwrap();
    let mut native = crate::native::F3dNative::default();
    native
        .design_construction_operand_groups
        .push(group.clone());
    if duplicate {
        native.design_construction_operand_groups.push(group);
    }
    if valid {
        native.design_parameter_scopes.push(scope);
        for (index, offset) in [(100, 1_000), (101, 1_100)] {
            native.design_record_headers.push(DesignRecordHeader {
                id: format!("{stream}:design-record-header#{index}"),
                record_index: index,
                class_tag: "277".to_owned().try_into().unwrap(),
                byte_offset: offset,
            });
        }
    }
    native
}

fn tail_findings(byte_offset: u64, flag: bool) -> Vec<cadmpeg_ir::report::check::Finding> {
    reference_findings(byte_offset, flag, 10, 1_030)
}

fn reference_findings(
    byte_offset: u64,
    flag: bool,
    reference_span: u64,
    reference_offset: u64,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    use crate::records::{
        decal::DesignRecordHeader,
        identity::Located,
        sketch_placement::SketchPlacementMatrix,
        topology::construction::{
            DesignConstructionOperandDualTransform, DesignConstructionOperandFlag,
            DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
        },
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut native = native(true, false);
        let class_tag: crate::records::references::DesignClassTag =
            "280".to_owned().try_into().unwrap();
        let mut frame = DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 1_021,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: vec![Located {
                    value: 102,
                    offset: reference_offset,
                }],
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 1_048 + reference_span,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 1_052 + reference_span,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap();
        if flag {
            frame
                .try_set_trailing_flags(vec![DesignConstructionOperandFlag {
                    record_index: 102,
                    byte_offset,
                    class_tag: class_tag.clone(),
                    value: true,
                    value_offset: byte_offset.saturating_add(22),
                }])
                .unwrap();
        } else {
            frame
                .try_set_trailing_dual_transforms(vec![DesignConstructionOperandDualTransform {
                    record_index: 102,
                    byte_offset,
                    class_tag: class_tag.clone(),
                    first_transform: SketchPlacementMatrix::IDENTITY,
                    first_transform_offset: byte_offset.saturating_add(21),
                    second_transform: SketchPlacementMatrix::IDENTITY,
                    second_transform_offset: byte_offset.saturating_add(149),
                }])
                .unwrap();
        }
        native.design_construction_operand_groups[0].frame = frame;
        native.design_construction_operand_groups[0].paired_byte_offset = 1_070 + reference_span;
        native.design_record_headers.push(DesignRecordHeader {
            id: "f3d:Design/BulkStream.dat:design-record-header#102".into(),
            record_index: 102,
            class_tag,
            byte_offset,
        });
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        findings
    })
}

#[test]
fn construction_group_accepts_short_and_typed_reference_spans() {
    for span in [10, 50] {
        assert!(reference_findings(2_000, true, span, 1_030).is_empty());
    }
}

#[test]
fn construction_group_rejects_mutated_reference_offsets() {
    for span in [10, 50] {
        for offset in [1_029, 1_031, u64::MAX] {
            let findings = reference_findings(2_000, true, span, offset);
            assert_eq!(findings.len(), 1);
            assert_eq!(
                findings[0].message,
                "Fusion Design construction operand group has an invalid frame"
            );
        }
    }
}

#[test]
fn construction_group_preserves_representable_tail_offsets() {
    assert!(tail_findings(2_000, false).is_empty());
    assert!(tail_findings(2_000, true).is_empty());
}

#[test]
fn construction_group_rejects_overflowed_first_transform() {
    assert_eq!(tail_findings(u64::MAX, false).len(), 1);
}

#[test]
fn construction_group_rejects_overflowed_second_transform() {
    assert_eq!(tail_findings(u64::MAX - 100, false).len(), 1);
}

#[test]
fn construction_group_rejects_overflowed_flag() {
    assert_eq!(tail_findings(u64::MAX, true).len(), 1);
}

#[test]
fn hole_construction_group_accepts_its_retained_auxiliary_role() {
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut native = native(true, false);
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X21);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        assert!(findings.is_empty());
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        assert_eq!(findings.len(), 1);
    });
}

#[test]
fn move_face_group_requires_the_selected_face_role() {
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        identity::ReferenceRun,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let kind = DesignFeatureKind::MoveFace;
        let mut native = native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            kind,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![100, 101, 300]);
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        native.design_parameter_scopes = vec![scope];
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X10);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        assert!(findings.is_empty(), "{findings:?}");
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        assert_eq!(findings.len(), 1);
    });
}

#[test]
fn align_group_requires_the_body_or_geometry_role() {
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        identity::ReferenceRun,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let mut native = native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Align,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![100, 101, 300]);
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        native.design_parameter_scopes = vec![scope];
        for (role, findings_expected) in [
            (DesignOperandRole::BODIES_A, 0),
            (DesignOperandRole::ROLE_0X5, 0),
            (DesignOperandRole::ROLE_0X10, 1),
        ] {
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.len(), findings_expected, "{role:?} {findings:?}");
        }
    });
}

struct RibGroup {
    kind: crate::records::feature::scope::DesignFeatureKind,
    role: crate::records::topology::construction::DesignConstructionOperandRole,
    profile_group: u32,
    body_group: u32,
    payload: bool,
    members: &'static [u32],
}

fn rib_group(
    kind: crate::records::feature::scope::DesignFeatureKind,
    role: crate::records::topology::extrude_selection::DesignOperandRole,
    profile_group: u32,
    body_group: u32,
) -> RibGroup {
    RibGroup {
        kind,
        role: crate::records::topology::construction::DesignConstructionOperandRole::Other(role),
        profile_group,
        body_group,
        payload: true,
        members: &[101],
    }
}

fn rib_group_findings(case: RibGroup) -> usize {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::{
            rib::DesignRibOperation,
            scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayload},
        },
        identity::{Located, ReferenceRun},
        topology::construction::{
            DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
            DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
        },
    };
    let at = |value| Located { value, offset: 0 };
    let web = case.kind == DesignFeatureKind::Web;
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let mut native = native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            case.kind,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(
                    std::iter::once(100)
                        .chain(case.members.iter().copied())
                        .collect(),
                );
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
                let rib = case.payload.then(|| DesignRibOperation {
                    curves: Vec::new(),
                    profile_groups: vec![at(case.profile_group)],
                    flipped: Located {
                        value: false,
                        offset: 0,
                    },
                    symmetric: Located {
                        value: true,
                        offset: 0,
                    },
                    wall_controls: [Located {
                        value: false,
                        offset: 0,
                    }; 3],
                    extended: None,
                    depth_owner: None,
                    draft_owner: at(121),
                    fillet_owner: at(122),
                    thickness_owner: at(120),
                    body_group: at(case.body_group),
                });
                draft.payload = if web {
                    DesignScopePayload::Web(rib)
                } else {
                    DesignScopePayload::Rib(rib)
                };
            })
            .unwrap();
        native.design_parameter_scopes = vec![scope];
        let shift = 11 * (u64::try_from(case.members.len()).unwrap() - 1);
        let draft = DesignConstructionOperandGroupDraft {
            id: "f3d:Design/BulkStream.dat:design-construction-operand-group#100".to_owned(),
            scope_record_index: 10,
            scope_reference_ordinal: 0,
            record_index: 100,
            byte_offset: 1_000,
            class_tag: "277".to_owned().try_into().unwrap(),
            members: (0u64..)
                .zip(case.members)
                .map(|(place, value)| Located {
                    value: *value,
                    offset: 1_026 + 11 * place,
                })
                .collect(),
            lost_edge_references: Vec::new(),
            frame: DesignConstructionOperandGroupFrame::try_from(
                DesignConstructionOperandGroupFrameDraft {
                    member_count_offset: 1_021,
                    auxiliary_records: Vec::new(),
                    auxiliary_paths: Vec::new(),
                    trailing_records: Vec::new(),
                    trailing_transforms: Vec::new(),
                    trailing_dual_transforms: Vec::new(),
                    trailing_flags: Vec::new(),
                    opaque_index: 1,
                    opaque_index_offset: 1_058 + shift,
                    opaque_scalar: 0.0,
                    opaque_scalar_offset: 1_062 + shift,
                    variant: false,
                    closing_flag: false,
                },
            )
            .unwrap(),
            operand_role: case.role,
            role_offset: 1_040 + shift,
            paired_class_tag: "258".to_owned().try_into().unwrap(),
            paired_byte_offset: 1_080 + shift,
        };
        native.design_construction_operand_groups[0] =
            DesignConstructionOperandGroup::try_from(draft).unwrap();
        for value in case.members.iter().filter(|value| **value != 101) {
            native.design_record_headers.push(DesignRecordHeader {
                id: format!("f3d:Design/BulkStream.dat:design-record-header#{value}"),
                record_index: *value,
                class_tag: "277".to_owned().try_into().unwrap(),
                byte_offset: 1_100 + u64::from(*value),
            });
        }
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        findings.len()
    })
}

#[test]
fn a_rib_or_web_admits_its_profile_and_body_groups() {
    use crate::records::{
        feature::scope::DesignFeatureKind, topology::extrude_selection::DesignOperandRole,
    };
    for kind in [DesignFeatureKind::Rib, DesignFeatureKind::Web] {
        for members in [&[101][..], &[101, 102][..]] {
            let profile = RibGroup {
                members,
                ..rib_group(kind.clone(), DesignOperandRole::ROLE_0X21, 100, 110)
            };
            assert_eq!(rib_group_findings(profile), 0, "{kind:?} {members:?}");
        }
        assert_eq!(
            rib_group_findings(rib_group(
                kind.clone(),
                DesignOperandRole::BODIES_A,
                110,
                100
            )),
            0
        );
    }
}

#[test]
fn a_rib_or_web_group_outside_its_role_record_member_count_or_payload_is_refused() {
    use crate::records::{
        feature::scope::DesignFeatureKind,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    for kind in [DesignFeatureKind::Rib, DesignFeatureKind::Web] {
        let cases = [
            rib_group(kind.clone(), DesignOperandRole::ROLE_0X21, 110, 100),
            rib_group(kind.clone(), DesignOperandRole::BODIES_A, 100, 110),
            rib_group(kind.clone(), DesignOperandRole::ROLE_0X10, 100, 100),
            RibGroup {
                payload: false,
                ..rib_group(kind.clone(), DesignOperandRole::ROLE_0X21, 100, 110)
            },
            RibGroup {
                payload: false,
                ..rib_group(kind.clone(), DesignOperandRole::BODIES_A, 110, 100)
            },
            RibGroup {
                members: &[101, 102],
                ..rib_group(kind.clone(), DesignOperandRole::BODIES_A, 110, 100)
            },
            RibGroup {
                role: DesignConstructionOperandRole::ExtrudeBodiesA,
                ..rib_group(kind.clone(), DesignOperandRole::BODIES_A, 110, 100)
            },
        ];
        for (place, case) in cases.into_iter().enumerate() {
            assert_eq!(rib_group_findings(case), 1, "{kind:?} case {place}");
        }
    }
}

#[test]
fn mesh_face_group_scope_keeps_native_body_group_guards() {
    use crate::records::{
        feature::scope::DesignScopePayload,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    for combine in [false, true] {
        for mutation in 0..5 {
            crate::test_support::with_decode_context(|decode| {
                let ir = cadmpeg_ir::CadIr::empty();
                let mut native = native(true, false);
                native.design_parameter_scopes[0]
                    .try_edit(|draft| {
                        let data = (mutation != 1).then(Default::default);
                        draft.payload = if combine {
                            DesignScopePayload::CombineFaceGroups(data)
                        } else {
                            DesignScopePayload::GenerateFaceGroups(data)
                        };
                    })
                    .unwrap();
                let group = &mut native.design_construction_operand_groups[0];
                match mutation {
                    2 => {
                        group.operand_role =
                            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
                    }
                    3 => group.frame.member_count_offset += 1,
                    4 => group.scope_reference_ordinal = 1,
                    _ => {}
                }
                let ctx = super::super::Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                super::super::construction_operands::validate_construction_operand_groups(
                    &ctx,
                    &mut findings,
                );
                assert_eq!(findings.is_empty(), mutation == 0, "{findings:?}");
            });
        }
    }
}

#[test]
fn thread_face_group_does_not_require_a_specialized_thread_payload() {
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        identity::ReferenceRun,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let mut native = native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Thread,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        native.design_parameter_scopes = vec![scope];
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X10);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        assert!(findings.is_empty(), "{findings:?}");
        native.design_construction_operand_groups[0].operand_role =
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        assert_eq!(findings.len(), 1);
    });
}

#[test]
fn revolve_target_group_requires_a_scope_without_an_angle_construction() {
    use crate::records::{
        feature::{
            extrude::DesignExtrudeOperation,
            path_features::{DesignPathFeatureConstruction, DesignRevolveConstruction},
            scope::{DesignFeatureKind, DesignParameterScope},
        },
        identity::ReferenceRun,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    let scope = |angle: bool| {
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Revolve,
            10,
        );
        scope
            .try_edit(|draft| {
                if angle {
                    draft.payload =
                        DesignPathFeatureConstruction::Revolve(DesignRevolveConstruction {
                            operation: DesignExtrudeOperation::NewBody,
                            operation_offset: 0,
                            travel:
                                crate::records::feature::path_features::DesignRevolveTravel::Angle(
                                    cadmpeg_ir::scalar::PositiveAngle::new(1.0).unwrap(),
                                ),
                            angle_record_index: 300,
                            angle_offset: 0,
                            second_side: None,
                            opposite_angle: None,
                            solid: None,
                            reversed: false,
                        })
                        .into();
                }
                draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        for (angle, role, finding_count) in [
            (false, DesignOperandRole::ROLE_0X5, 0),
            (true, DesignOperandRole::ROLE_0X5, 1),
            (false, DesignOperandRole::ROLE_0X10, 1),
        ] {
            let mut native = native(true, false);
            native.design_parameter_scopes = vec![scope(angle)];
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(
                findings.len(),
                finding_count,
                "{angle} {role:?}: {findings:?}"
            );
        }
    });
}

/// A pattern scope with a first group of role `first` over reference one and,
/// when given, a second group of role `second` over reference three.
fn pattern_native(
    kind: crate::records::feature::scope::DesignFeatureKind,
    first: crate::records::topology::extrude_selection::DesignOperandRole,
    second: Option<crate::records::topology::extrude_selection::DesignOperandRole>,
) -> crate::native::F3dNative {
    use crate::records::{
        decal::DesignRecordHeader, feature::scope::DesignParameterScope, identity::ReferenceRun,
        topology::construction::DesignConstructionOperandRole,
    };
    let stream = "f3d:Design/BulkStream.dat";
    let mut native = native(true, false);
    let mut scope =
        DesignParameterScope::empty(&format!("{stream}:design-parameter-scope#10"), kind, 10);
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(if second.is_some() {
                vec![100, 101, 102, 103]
            } else {
                vec![100, 101]
            });
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    native.design_parameter_scopes = vec![scope];
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(first);
    if let Some(second) = second {
        let mut group = json::to_value(&native.design_construction_operand_groups[0]).unwrap();
        group["id"] = format!("{stream}:design-construction-operand-group#2000").into();
        group["record_index"] = 102.into();
        group["scope_reference_ordinal"] = 2.into();
        group["byte_offset"] = 2_000.into();
        group["member_offsets"] = cadmpeg_core::json!([2_026]);
        group["members"] = cadmpeg_core::json!([103]);
        group["frame"]["member_count_offset"] = 2_021.into();
        group["frame"]["opaque_index_offset"] = 2_058.into();
        group["frame"]["opaque_scalar_offset"] = 2_062.into();
        group["role_offset"] = 2_040.into();
        group["paired_byte_offset"] = 2_080.into();
        let mut group: crate::records::topology::construction::DesignConstructionOperandGroup =
            json::from_value(group).unwrap();
        group.operand_role = DesignConstructionOperandRole::Other(second);
        native.design_construction_operand_groups.push(group);
        for (index, offset) in [(102, 2_000), (103, 2_100)] {
            native.design_record_headers.push(DesignRecordHeader {
                id: format!("{stream}:design-record-header#{index}"),
                record_index: index,
                class_tag: "277".to_owned().try_into().unwrap(),
                byte_offset: offset,
            });
        }
    }
    native
}

fn invalid_group_records(native: &crate::native::F3dNative) -> Vec<String> {
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let ctx = super::super::Ctx::new(
            &ir,
            native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        findings
            .iter()
            .filter(|finding| {
                finding.message == "Fusion Design construction operand group has an invalid frame"
            })
            .map(|finding| finding.entity.clone().unwrap_or_default())
            .collect()
    })
}

#[test]
fn a_pattern_admits_a_selected_face_group_and_refuses_other_face_roles() {
    use crate::records::feature::scope::DesignFeatureKind::{CPattern, RPattern};
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    for kind in [RPattern, CPattern] {
        for role in [Role::ROLE_0X10, Role::BODIES_A, Role::BODIES_B] {
            let native = pattern_native(kind.clone(), role, None);
            assert!(invalid_group_records(&native).is_empty(), "{role:?}");
        }
        for role in [Role::ROLE_0X5, Role::ROLE_0X21, Role::ROLE_0X9] {
            let native = pattern_native(kind.clone(), role, None);
            assert_eq!(invalid_group_records(&native).len(), 1, "{role:?}");
        }
    }
}

#[test]
fn a_mixed_pattern_scope_judges_each_group_by_its_own_role() {
    use crate::records::feature::scope::DesignFeatureKind::RPattern;
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    let admitted = pattern_native(RPattern, Role::BODIES_A, Some(Role::ROLE_0X10));
    assert!(invalid_group_records(&admitted).is_empty());
    let refused = pattern_native(RPattern, Role::ROLE_0X10, Some(Role::ROLE_0X5));
    assert_eq!(
        invalid_group_records(&refused),
        ["f3d:Design/BulkStream.dat:design-construction-operand-group#2000"]
    );
}

#[test]
fn a_selected_face_group_stays_refused_outside_the_patterns() {
    use crate::records::feature::scope::DesignFeatureKind::Scale;
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    let native = pattern_native(Scale, Role::ROLE_0X10, None);
    assert_eq!(invalid_group_records(&native).len(), 1);
}

/// A pattern scope whose only group is a path-carried seed: no member, two
/// auxiliary references that `paths` of which decode as construction-operand
/// paths, and one trailing reference.
fn path_seed_native(
    kind: crate::records::feature::scope::DesignFeatureKind,
    paths: usize,
    edit: impl FnOnce(&mut serde_json::Value),
) -> crate::native::F3dNative {
    use crate::records::{
        decal::DesignRecordHeader,
        topology::{
            construction::{
                DesignConstructionOperandPath, DesignConstructionOperandPathDraft,
                DesignConstructionPathPlacement,
            },
            extrude_selection::DesignOperandRole,
        },
    };
    let stream = "f3d:Design/BulkStream.dat";
    let mut native = pattern_native(kind, DesignOperandRole::PATH_SEED, None);
    let mut group = json::to_value(&native.design_construction_operand_groups[0]).unwrap();
    group["members"] = cadmpeg_core::json!([]);
    group["member_offsets"] = cadmpeg_core::json!([]);
    group["frame"]["auxiliary_record_indices"] = cadmpeg_core::json!([103, 106]);
    group["frame"]["auxiliary_record_offsets"] = cadmpeg_core::json!([1_026, 1_037]);
    group["frame"]["trailing_record_indices"] = cadmpeg_core::json!([109]);
    group["frame"]["trailing_record_offsets"] = cadmpeg_core::json!([1_030]);
    edit(&mut group);
    let mut group: crate::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(group).unwrap();
    let path = |record_index: u32, byte_offset: u64, placement| {
        let scope_offset = byte_offset
            + match placement {
                DesignConstructionPathPlacement::Transform(_) => 198,
                DesignConstructionPathPlacement::Compact(_) => 70,
            };
        DesignConstructionOperandPath::try_new(DesignConstructionOperandPathDraft {
            record_index,
            byte_offset,
            class_tag: "390".to_owned().try_into().unwrap(),
            entity_ref: 55,
            entity_ref_offset: byte_offset + 57,
            placement,
            scope_record_index: 10,
            scope_record_index_offset: scope_offset,
            nested_record_index: record_index + 2,
            nested_record_index_offset: scope_offset + 11,
            following_record_index: record_index + 1,
            following_byte_offset: scope_offset + 27,
            following_class_tag: "295".to_owned().try_into().unwrap(),
        })
        .unwrap()
    };
    let decoded = [
        path(103, 1_200, DesignConstructionPathPlacement::Compact(true)),
        path(
            106,
            1_500,
            DesignConstructionPathPlacement::Transform(
                crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            ),
        ),
    ];
    group
        .frame
        .try_set_auxiliary_paths(decoded.into_iter().take(paths).collect())
        .unwrap();
    native.design_construction_operand_groups[0] = group;
    for (index, class_tag, offset) in [
        (103, "390", 1_200),
        (104, "295", 1_297),
        (105, "295", 1_400),
        (106, "390", 1_500),
        (107, "295", 1_725),
        (108, "295", 1_700),
        (109, "294", 1_800),
    ] {
        native.design_record_headers.push(DesignRecordHeader {
            id: format!("{stream}:design-record-header#{index}"),
            record_index: index,
            class_tag: class_tag.to_owned().try_into().unwrap(),
            byte_offset: offset,
        });
    }
    native
}

#[test]
fn a_pattern_admits_a_path_carried_seed_group_without_members() {
    use crate::records::feature::scope::DesignFeatureKind::{CPattern, RPattern};
    for kind in [RPattern, CPattern] {
        assert!(invalid_group_records(&path_seed_native(kind, 2, |_| {})).is_empty());
    }
}

#[test]
fn a_path_carried_seed_group_admits_either_variant() {
    use crate::records::feature::scope::DesignFeatureKind::RPattern;
    let variant = path_seed_native(RPattern, 2, |group| group["frame"]["variant"] = true.into());
    assert!(invalid_group_records(&variant).is_empty());
}

#[test]
fn a_path_carried_seed_group_keeps_its_exact_shape() {
    use crate::records::feature::scope::DesignFeatureKind::{Fillet, RPattern};
    let bare_references = path_seed_native(RPattern, 0, |_| {});
    let one_path = path_seed_native(RPattern, 1, |_| {});
    let member = path_seed_native(RPattern, 2, |group| {
        group["members"] = cadmpeg_core::json!([101]);
        group["member_offsets"] = cadmpeg_core::json!([1_026]);
    });
    let outside_patterns = path_seed_native(Fillet, 2, |_| {});
    for native in [bare_references, one_path, member, outside_patterns] {
        assert_eq!(invalid_group_records(&native).len(), 1);
    }
}

#[test]
fn a_loft_construction_group_admits_the_point_role() {
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut native = native(true, false);
        native.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.payload = crate::records::feature::scope::DesignScopePayload::Loft(Some(
                    crate::records::feature::path_features::DesignLoftConstruction {
                        operation:
                            crate::records::feature::extrude::DesignExtrudeOperation::NewBody,
                        operation_offset: draft.byte_offset + 29,
                        reference_target: None,
                        section_records: Vec::new(),
                        rail_groups: Vec::new(),
                        closed_flag: None,
                        solid_flag: None,
                        merge_flag: None,
                        first_condition: None,
                        last_condition: None,
                    },
                ));
            })
            .unwrap();
        for (role, admitted) in [
            (DesignOperandRole::ROLE_0X21, true),
            (DesignOperandRole::ROLE_0X10, false),
        ] {
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.is_empty(), admitted, "{role:?}: {findings:?}");
        }
    });
}

#[test]
fn a_surface_patch_group_admits_boundary_profile_and_interior_roles() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;

    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let mut native = native(true, false);
        native.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.payload =
                    DesignScopePayload::try_from(DesignFeatureKind::SurfacePatch).unwrap();
                draft.layout_fixture_tail();
            })
            .unwrap();
        for (role, admitted) in [
            (DesignOperandRole::BODIES_A, true),
            (DesignOperandRole::PROFILE, true),
            (DesignOperandRole::ROLE_0X21, true),
            (DesignOperandRole::ROLE_0X10, false),
        ] {
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.is_empty(), admitted, "{role:?}: {findings:?}");
        }
    });
}

#[test]
fn a_path_pattern_group_role_matches_its_scope_reference_ordinal() {
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        identity::ReferenceRun,
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let owned_findings =
            |members: Vec<u32>, owned: &[u32], ordinal: u32, role: DesignOperandRole| {
                let mut native = native(true, false);
                for (local_ordinal, record_index) in (0..).zip(owned) {
                    native.design_parameter_owners.push(
                        crate::records::parameters::DesignParameterOwner::try_from(
                            crate::records::parameters::DesignParameterOwnerWire {
                                id: format!(
                                "f3d:Design/BulkStream.dat:design-parameter-owner#{record_index}"
                            ),
                                byte_offset: 5_000 + u64::from(*record_index),
                                frame_length: 99,
                                class_tag: "268".to_owned().try_into().unwrap(),
                                record_index: *record_index,
                                scope_record_index: 10,
                                local_ordinal,
                                evaluated_value: 0.5,
                                evaluated_value_offset: 5_040 + u64::from(*record_index),
                                parameter_record_index: record_index + 1,
                                owned_ordinal: local_ordinal,
                                variant: None,
                                companion_record_index: record_index + 2,
                            },
                        )
                        .unwrap(),
                    );
                }
                let mut scope = DesignParameterScope::empty(
                    "f3d:Design/BulkStream.dat:design-parameter-scope#10",
                    DesignFeatureKind::PathPattern,
                    10,
                );
                scope
                    .try_edit(|draft| {
                        draft.reference_members = ReferenceRun::unlocated(members.clone());
                        draft.layout_fixture_references();
                        draft.paired_byte_offset =
                            draft.paired_byte_offset.max(draft.kind_offset + 96);
                        draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                        draft.layout_fixture_tail();
                    })
                    .unwrap();
                native.design_parameter_scopes = vec![scope];
                native.design_construction_operand_groups[0].scope_reference_ordinal = ordinal;
                native.design_construction_operand_groups[0].operand_role =
                    DesignConstructionOperandRole::Other(role);
                let ctx = super::super::Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                super::super::construction_operands::validate_construction_operand_groups(
                    &ctx,
                    &mut findings,
                );
                findings.len()
            };
        let findings = |members: Vec<u32>, ordinal: u32, role: DesignOperandRole| {
            owned_findings(members, &[], ordinal, role)
        };
        let seed_table = || vec![300, 100, 101];
        let path_table = || vec![300, 301, 302, 100, 101];
        assert_eq!(findings(seed_table(), 1, DesignOperandRole::BODIES_B), 0);
        assert_eq!(findings(seed_table(), 1, DesignOperandRole::ROLE_0X10), 0);
        assert_eq!(findings(seed_table(), 1, DesignOperandRole::BODIES_A), 0);
        assert_eq!(findings(seed_table(), 1, DesignOperandRole::ROLE_0X21), 1);
        assert_eq!(findings(seed_table(), 1, DesignOperandRole::ROLE_0X5), 1);
        assert_eq!(findings(path_table(), 3, DesignOperandRole::ROLE_0X5), 0);
        assert_eq!(findings(path_table(), 3, DesignOperandRole::BODIES_B), 1);
        // A seed group moves to reference three when references one and two
        // name the count and distance owners of the scope.
        let owned_table = || vec![300, 301, 304, 100, 101];
        for role in [DesignOperandRole::BODIES_B, DesignOperandRole::ROLE_0X10] {
            assert_eq!(
                owned_findings(owned_table(), &[301, 304], 3, role),
                0,
                "{role:?}"
            );
        }
        assert_eq!(
            owned_findings(owned_table(), &[301], 3, DesignOperandRole::BODIES_B),
            1
        );
        assert_eq!(
            owned_findings(owned_table(), &[301, 304], 2, DesignOperandRole::BODIES_B),
            1
        );
    });
}

#[test]
fn sheet_metal_fold_and_line_bend_groups_validate_their_source_roles() {
    use crate::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        topology::{
            construction::DesignConstructionOperandRole, extrude_selection::DesignOperandRole,
        },
    };
    for (kind, role, valid) in [
        (DesignFeatureKind::Bend, DesignOperandRole::ROLE_0X21, true),
        (DesignFeatureKind::Bend, DesignOperandRole::ROLE_0X10, true),
        (DesignFeatureKind::Bend, DesignOperandRole::BODIES_A, false),
        (
            DesignFeatureKind::ContourFlange,
            DesignOperandRole::PROFILE,
            true,
        ),
        (
            DesignFeatureKind::ContourFlange,
            DesignOperandRole::BODIES_A,
            false,
        ),
        (
            DesignFeatureKind::Unfold,
            DesignOperandRole::ROLE_0X10,
            true,
        ),
        (DesignFeatureKind::Unfold, DesignOperandRole::BODIES_A, true),
        (
            DesignFeatureKind::Unfold,
            DesignOperandRole::BODIES_B,
            false,
        ),
        (DesignFeatureKind::Refold, DesignOperandRole::BODIES_B, true),
        (
            DesignFeatureKind::Refold,
            DesignOperandRole::ROLE_0X10,
            false,
        ),
    ] {
        crate::test_support::with_decode_context(|decode| {
            let ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let mut native = native(true, false);
            let mut scope = DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#10",
                kind,
                10,
            );
            crate::design::test_support::name_scope_references(&mut scope, [100, 101]);
            native.design_parameter_scopes[0] = scope;
            native.design_construction_operand_groups[0].scope_reference_ordinal = 1;
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.is_empty(), valid, "{findings:?}");
        });
    }
}

/// Findings for the fixture group under a scope of `kind` with role `role`,
/// its member count `prefix` bytes after the group header, and the scope
/// payload set by `payload`.
fn scoped_group_findings(
    kind: crate::records::feature::scope::DesignFeatureKind,
    role: crate::records::topology::extrude_selection::DesignOperandRole,
    prefix: u64,
    payload: Option<crate::records::feature::scope::DesignScopePayload>,
) -> usize {
    use crate::records::{
        feature::scope::DesignParameterScope, identity::ReferenceRun,
        topology::construction::DesignConstructionOperandRole,
    };
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let mut native = native(true, false);
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            kind,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
                if let Some(payload) = payload {
                    draft.payload = payload;
                }
            })
            .unwrap();
        native.design_parameter_scopes = vec![scope];
        let shift = prefix - 21;
        let mut group = json::to_value(&native.design_construction_operand_groups[0]).unwrap();
        group["member_offsets"] = cadmpeg_core::json!([1_026 + shift]);
        group["frame"]["member_count_offset"] = (1_021 + shift).into();
        group["frame"]["opaque_index_offset"] = (1_058 + shift).into();
        group["frame"]["opaque_scalar_offset"] = (1_062 + shift).into();
        group["role_offset"] = (1_040 + shift).into();
        group["paired_byte_offset"] = (1_080 + shift).into();
        let mut group: crate::records::topology::construction::DesignConstructionOperandGroup =
            json::from_value(group).unwrap();
        group.operand_role = DesignConstructionOperandRole::Other(role);
        native.design_construction_operand_groups = vec![group];
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        findings.len()
    })
}

#[test]
fn a_split_face_tool_group_has_the_property_block_prefix_for_either_tool_role() {
    use crate::records::feature::scope::DesignFeatureKind::SplitFace;
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    for role in [Role::ROLE_0X9, Role::ROLE_0X21] {
        assert_eq!(
            scoped_group_findings(SplitFace, role, 88, None),
            0,
            "{role:?}"
        );
        assert_eq!(
            scoped_group_findings(SplitFace, role, 21, None),
            1,
            "{role:?}"
        );
    }
    assert_eq!(
        scoped_group_findings(SplitFace, Role::ROLE_0X10, 21, None),
        0
    );
}

#[test]
fn a_thicken_body_group_is_the_target_of_its_stored_boolean() {
    use crate::records::feature::direct_face::{
        DesignThickenBoolean, DesignThickenBooleanOperation, DesignThickenOperation,
    };
    use crate::records::feature::scope::{DesignFeatureKind::Thicken, DesignScopePayload};
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    let payload = |target: Option<u32>| {
        Some(DesignScopePayload::Thicken(Some(DesignThickenOperation {
            boolean: target.map(|target_group_record_index| DesignThickenBoolean {
                operation: DesignThickenBooleanOperation::Cut,
                operation_offset: 0,
                target_group_record_index,
            }),
            ..DesignThickenOperation::default()
        })))
    };
    assert_eq!(
        scoped_group_findings(Thicken, Role::BODIES_A, 21, payload(Some(100))),
        0
    );
    assert_eq!(
        scoped_group_findings(Thicken, Role::BODIES_A, 21, payload(Some(300))),
        1
    );
    assert_eq!(
        scoped_group_findings(Thicken, Role::BODIES_A, 21, payload(None)),
        1
    );
    assert_eq!(
        scoped_group_findings(Thicken, Role::ROLE_0X5, 21, payload(None)),
        0
    );
    assert_eq!(
        scoped_group_findings(Thicken, Role::BODIES_B, 21, payload(Some(100))),
        1
    );
}

#[test]
fn localized_mirror_construction_groups_validate_by_family() {
    use crate::records::feature::scope::{DesignFeatureKind::Mirror, DesignParameterScope};
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;

    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for (role, prefix, expected) in [
            (Role::ROLE_0X5, 21, 0),
            (Role::ROLE_0X10, 21, 0),
            (Role::BODIES_A, 21, 0),
            (Role::BODIES_B, 21, 0),
        ] {
            let mut data = native(true, false);
            let mut scope =
                DesignParameterScope::empty(&data.design_parameter_scopes[0].id, Mirror, 10);
            scope
                .try_edit(|draft| {
                    draft.reference_members =
                        crate::records::identity::ReferenceRun::unlocated(vec![100, 101]);
                    draft.layout_fixture_references();
                    draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                    draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                    draft.layout_fixture_tail();
                })
                .unwrap();
            scope.source_kind = Some("Spiegeln".to_owned());
            data.design_parameter_scopes = vec![scope];
            let shift = prefix - 21;
            let mut group = json::to_value(&data.design_construction_operand_groups[0]).unwrap();
            group["member_offsets"] = cadmpeg_core::json!([1_026 + shift]);
            group["frame"]["member_count_offset"] = (1_021 + shift).into();
            group["frame"]["opaque_index_offset"] = (1_058 + shift).into();
            group["frame"]["opaque_scalar_offset"] = (1_062 + shift).into();
            group["role_offset"] = (1_040 + shift).into();
            group["paired_byte_offset"] = (1_080 + shift).into();
            let mut group: crate::records::topology::construction::DesignConstructionOperandGroup =
                json::from_value(group).unwrap();
            group.operand_role =
                crate::records::topology::construction::DesignConstructionOperandRole::Other(role);
            data.design_construction_operand_groups = vec![group];
            let ctx = super::super::Ctx::new(
                &ir,
                &data,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::super::construction_operands::validate_construction_operand_groups(
                &ctx,
                &mut findings,
            );
            assert_eq!(findings.len(), expected, "{role:?}: {findings:?}");
        }
    });
}

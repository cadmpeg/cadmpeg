// SPDX-License-Identifier: Apache-2.0

use crate::test_support::operand_group_frame;
use cadmpeg_core::serde_erase::json;

pub(super) fn native(valid: bool, duplicate: bool) -> crate::native::F3dNative {
    use crate::records::{
        decal::DesignRecordHeader,
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        identity::{Located, ReferenceRun},
        topology::construction::{
            DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
            DesignConstructionOperandGroupFrame, DesignConstructionOperandRole,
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
            draft.layout_fixture_frame();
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
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(1_021, 1_058))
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
    let mut native = native(true, false);
    let class_tag: crate::records::references::DesignClassTag =
        "280".to_owned().try_into().unwrap();
    let mut frame =
        DesignConstructionOperandGroupFrame::try_from(DesignConstructionOperandGroupFrameDraft {
            trailing_records: vec![Located {
                value: 102,
                offset: reference_offset,
            }],
            ..operand_group_frame(1_021, 1_048 + reference_span)
        })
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
    super::findings_of(
        &native,
        super::super::construction_operands::validate_construction_operand_groups,
    )
}

#[test]
fn construction_group_rejects_overflowed_first_transform() {
    assert_eq!(tail_findings(u64::MAX, false).len(), 1);
}

/// [`native`] whose scope is an empty scope of `kind` that references
/// `members`.
pub(super) fn native_with_scope(
    kind: crate::records::feature::scope::DesignFeatureKind,
    members: Vec<u32>,
) -> crate::native::F3dNative {
    let mut native = native(true, false);
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        kind,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .unwrap();
    native.design_parameter_scopes = vec![scope];
    native
}

/// The group findings for `native` beside an empty document.
pub(super) fn group_findings(
    native: &crate::native::F3dNative,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let ctx = super::validation_ctx(&ir, native, decode);
        let mut findings = Vec::new();
        super::super::construction_operands::validate_construction_operand_groups(
            &ctx,
            &mut findings,
        );
        findings
    })
}

/// Moves the fixture group of `native` so that its member count is `prefix`
/// bytes after the group header, and gives it `role`.
fn shift_group(
    native: &mut crate::native::F3dNative,
    prefix: u64,
    role: crate::records::topology::extrude_selection::DesignOperandRole,
) {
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
    group.operand_role =
        crate::records::topology::construction::DesignConstructionOperandRole::Other(role);
    native.design_construction_operand_groups = vec![group];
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
    let mut native = native_with_scope(kind, vec![100, 101]);
    if let Some(payload) = payload {
        native.design_parameter_scopes[0]
            .try_edit(|draft| draft.payload = payload)
            .unwrap();
    }
    shift_group(&mut native, prefix, role);
    group_findings(&native).len()
}

#[test]
fn a_contour_flange_body_role_group_is_the_profile_of_its_current_frame() {
    use crate::records::feature::scope::{DesignFeatureKind::ContourFlange, DesignScopePayload};
    use crate::records::topology::extrude_selection::DesignOperandRole as Role;
    let payload = |profile_group: u32| {
        let operation = json::from_value(cadmpeg_core::json!({
            "operation": {"value": 4, "offset": 0},
            "current": {
                "extent": "one_side",
                "side": "side_one",
                "profile_group": {"value": profile_group, "offset": 0},
                "bend_radius_override": false,
            },
        }));
        Some(DesignScopePayload::ContourFlange(Some(operation.unwrap())))
    };
    for (role, profile_group, findings) in [
        (Role::BODIES_A, 100, 0),
        (Role::BODIES_A, 300, 1),
        (Role::PROFILE, 100, 0),
        (Role::BODIES_B, 100, 1),
    ] {
        assert_eq!(
            scoped_group_findings(ContourFlange, role, 21, payload(profile_group)),
            findings,
            "{role:?} {profile_group}"
        );
    }
}

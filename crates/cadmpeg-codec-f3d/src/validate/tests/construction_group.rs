// SPDX-License-Identifier: Apache-2.0

use crate::test_support::operand_group_frame;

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

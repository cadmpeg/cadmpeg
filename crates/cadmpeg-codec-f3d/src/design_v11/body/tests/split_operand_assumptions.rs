// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::split_face::{
    DesignSplitFaceCarrierFrame, DesignSplitFaceDirectionReference, DesignSplitFaceMethodControl,
    DesignSplitFaceOperation,
};
use crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;

fn body_split_by_faces(members: &[u32]) -> Stated {
    let targets = u32::try_from(members.len() + 1).unwrap();
    let mut document = Document::new([scope(DesignFeatureKind::Split)]).groups([
        group(0, 100, members, DesignOperandRole::ROLE_0X9),
        group(targets, 102, &[103], DesignOperandRole::BODIES_A),
    ]);
    document.records.design_face_operands.extend(
        members
            .iter()
            .zip(7..)
            .map(|(record, slot)| face_operand(*record, slot)),
    );
    document.stated()
}

#[test]
fn a_tool_group_of_several_faces_splits_the_bodies_with_a_loss() {
    for (members, assumed) in [(&[110][..], false), (&[110, 140][..], true)] {
        let stated = body_split_by_faces(members);
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::FeatureSplitBodyFaceToolGroupAssumed,
                "group 100 "
            ),
            assumed,
            "{members:?}"
        );
        let FeatureOperation::Split(split) = &stated.operation else {
            panic!("expected a split")
        };
        let SplitMode::ByTools {
            targets: Some(targets),
            tools: SplitTool::Geometry { tools, .. },
            ..
        } = &split.mode
        else {
            panic!("expected a split by geometry")
        };
        assert_eq!(names(targets), [103]);
        assert_eq!(picks(tools).len(), members.len());
    }
}

/// A face split along the vector of record 300, whose inline type qualifier is
/// `type_guid`.
fn face_split_along(type_guid: &str) -> Stated {
    let at = |value| Located { value, offset: 0 };
    let mut scope = scope(DesignFeatureKind::SplitFace);
    let DesignScopePayloadMut::SplitFace(slot) = scope.payload_mut() else {
        panic!("split-face scope")
    };
    *slot = Some(DesignSplitFaceOperation {
        control: Some(DesignSplitFaceMethodControl {
            family: 0,
            projection: 1,
            extension: 0,
        }),
        direction_reference: DesignSplitFaceDirectionReference::Local {
            target: at(300),
            inline_type_guid: Some(type_guid.to_owned()),
        },
        carrier_frame: Some(DesignSplitFaceCarrierFrame {
            primary_offset: 0,
            secondary_offset: 200,
            end_offset: 211,
            version: 1,
        }),
        direction: Some(Located {
            value: Some(crate::test_support::reals([0.0, 0.0, 1.0])),
            offset: 0,
        }),
        ..DesignSplitFaceOperation::unresolved(0)
    });
    Document::new([scope])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::ROLE_0X10),
        ])
        .stated()
}

#[test]
fn a_direction_record_of_another_type_gives_the_split_direction_with_a_loss() {
    for (type_guid, assumed) in [
        (POINT_DIRECTION_TYPE_GUID, false),
        ("0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", true),
    ] {
        let stated = face_split_along(type_guid);
        assert_eq!(
            stated.noted(F3dLossCode::FeatureSplitFaceCarrierTypeAssumed),
            assumed,
            "{type_guid}"
        );
        let FeatureOperation::Split(split) = &stated.operation else {
            panic!("expected a split")
        };
        let SplitMode::ByTools {
            targets: Some(targets),
            method: Some(SplitMethod::Project(projection)),
            ..
        } = &split.mode
        else {
            panic!("expected a projected split")
        };
        assert_eq!(names(targets), [103]);
        let ProjectionDirection::Along(direction) = &**projection else {
            panic!("expected a direction")
        };
        assert_eq!(direction.resolved, Some(UnitVector3::Z_AXIS));
        assert_eq!(names(reference(&direction.inputs[0])), [300]);
    }
}

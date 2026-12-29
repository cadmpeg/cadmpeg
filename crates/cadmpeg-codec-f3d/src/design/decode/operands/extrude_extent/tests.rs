// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::operand_group_frame;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeOperation, DesignExtrudePrologue,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroupDraft, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceEncoding;

fn scope(extent: DesignExtrudeExtent, start: DesignExtrudeStart) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#80",
        DesignFeatureKind::Extrude,
        80,
    )
    .unwrap();
    if let DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() {
        slot.get_or_insert_with(Default::default).extrude_prologue =
            Some(DesignExtrudePrologue::ReferenceAware {
                reference: None,
                common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                    operation: DesignExtrudeOperation::Cut,
                    operation_offset: 28,
                    direction_face_extend_values: [1, 1],
                    side_extent_discriminators: [2, 0],
                    side_extent_discriminator_offsets: [117, 280],
                    direction_face_extend_offsets: [32, 36],
                    direction_reversed: true,
                    direction_reversed_offset: 40,
                    solid_operation: true,
                    solid_operation_offset: 41,
                    start,
                    start_offset: 42,
                },
                first_side_target_ordinal: None,
                distance_tail: None,
                opaque_distance_word: None,
                extent,
            });
    }
    scope
}

fn group(usage: DesignExtrudeFaceRole) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        scope_reference_ordinal: 4,
        byte_offset: 900,
        class_tag: "317".to_owned().try_into().unwrap(),
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(921, 971))
            .unwrap(),
        role_offset: 953,
        paired_class_tag: "265".to_owned().try_into().unwrap(),
        paired_byte_offset: 1024,
        ..crate::design::test_support::operand_group_draft(
            "f3d:Design/BulkStream.dat:operand-group#90".into(),
            80,
            90,
            crate::design::test_support::located_members(&[201], 926),
            DesignConstructionOperandRole::ExtrudeFaces {
                encoding: DesignExtrudeFaceEncoding::Faces,
                usage,
            },
        )
    })
    .unwrap()
}

#[test]
fn missing_termination_keeps_the_prologue_and_reports_a_loss() {
    let scopes = [scope(
        DesignExtrudeExtent::OneSidedToFace,
        DesignExtrudeStart::FromFace,
    )];
    let before = scopes[0].extrude_prologue();
    let groups = [group(DesignExtrudeFaceRole::Start)];
    let losses = report_missing_terminations(&scopes, &groups);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.extrude-termination-missing"
    );
    assert!(before.is_some());
    assert_eq!(scopes[0].extrude_prologue(), before);
}

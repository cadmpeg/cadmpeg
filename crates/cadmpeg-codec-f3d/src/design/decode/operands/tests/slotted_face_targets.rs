// SPDX-License-Identifier: Apache-2.0
//! Two-target Extrude termination groups that the prologue slots name.

use super::body_target_groups::{group, SCOPE};
use crate::design::decode::operands::extrude_roles::assign_slotted_extrude_face_targets;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
};

const FIRST: u32 = 91;
const SECOND: u32 = 95;

fn two_target_extrude(operation: DesignExtrudeOperation, reversed: bool) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Extrude,
        SCOPE,
    )
    .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Extrude(slot) =
        scope.payload_mut()
    {
        slot.get_or_insert_with(Default::default).extrude_prologue =
            Some(DesignExtrudePrologue::ReferenceAware {
                reference: None,
                common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                    operation,
                    operation_offset: 28,
                    direction_face_extend_values: [2, 0],
                    side_extent_discriminators: [2, 2],
                    side_extent_discriminator_offsets: [117, 140],
                    direction_face_extend_offsets: [32, 36],
                    direction_reversed: reversed,
                    direction_reversed_offset: 40,
                    solid_operation: true,
                    solid_operation_offset: 41,
                    start: DesignExtrudeStart::ProfilePlane,
                    start_offset: 42,
                },
                first_side_target_ordinal: None,
                distance_tail: None,
                opaque_distance_word: None,
                extent: DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
            });
    }
    scope
}

fn target_group(record_index: u32, ordinal: u32) -> DesignConstructionOperandGroup {
    let mut target = group(DesignConstructionOperandRole::Other(
        DesignOperandRole::ROLE_0X5,
    ));
    target.record_index = record_index;
    target.scope_reference_ordinal = ordinal;
    target
}

fn assigned(scope: &DesignParameterScope) -> [DesignConstructionOperandRole; 2] {
    let mut groups = [target_group(FIRST, 9), target_group(SECOND, 11)];
    assign_slotted_extrude_face_targets(
        scope,
        &mut groups,
        Some([
            None,
            None,
            None,
            Some(60),
            Some(SECOND),
            Some(61),
            Some(FIRST),
        ]),
    );
    groups.map(|group| group.operand_role)
}

#[test]
fn slotted_targets_are_terminations_for_every_operation() {
    let termination = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::SelectedStart,
        usage: DesignExtrudeFaceRole::Termination,
    };
    for operation in [
        DesignExtrudeOperation::Join,
        DesignExtrudeOperation::Cut,
        DesignExtrudeOperation::Intersect,
        DesignExtrudeOperation::NewBody,
    ] {
        for reversed in [false, true] {
            assert_eq!(
                assigned(&two_target_extrude(operation, reversed)),
                [termination; 2],
                "{operation:?} reversed={reversed}"
            );
        }
    }
}

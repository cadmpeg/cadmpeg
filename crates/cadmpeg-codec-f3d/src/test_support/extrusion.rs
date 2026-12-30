// SPDX-License-Identifier: Apache-2.0
//! Extrusions that tests hand to the resolvers.

use std::collections::BTreeMap;

use crate::design::profiles::ProfileRef;
use crate::test_support::operand_group_frame;

use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
    ExtrudeShiftedCommon,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
    DesignParameterSource,
};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandRole,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";

pub(crate) fn distance(length: f64) -> TravelEnd {
    TravelEnd::Distance {
        length,
        drafted: false,
    }
}

pub(crate) fn travel(operation: DesignExtrudeOperation, sides: TravelSides) -> ExtrudeTravel {
    ExtrudeTravel {
        operation,
        reversed: Some(false),
        start: TravelStart::ProfilePlane,
        sides,
    }
}

pub(crate) fn shifted_mut(
    prologue: &mut DesignExtrudePrologue,
) -> Option<&mut ExtrudeShiftedCommon> {
    match prologue {
        DesignExtrudePrologue::LegacyDistance { .. } => None,
        DesignExtrudePrologue::ReferenceAware { common, .. }
        | DesignExtrudePrologue::ShiftedReferenceAware { common, .. }
        | DesignExtrudePrologue::LegacyShifted { common, .. } => Some(common),
    }
}

pub(crate) fn shifted_prologue(
    operation: DesignExtrudeOperation,
    operation_offset: u64,
    direction_reversed: bool,
    solid_operation: bool,
) -> DesignExtrudePrologue {
    DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
            operation,
            operation_offset,
            direction_face_extend_values: [1, 2],
            side_extent_discriminators: [1, 0],
            side_extent_discriminator_offsets: [0, 0],
            direction_face_extend_offsets: [0, 0],
            direction_reversed,
            direction_reversed_offset: 0,
            solid_operation,
            solid_operation_offset: 0,
            start: DesignExtrudeStart::ProfilePlane,
            start_offset: 0,
        },
        extent: None,
        distance_tail: None,
    }
}

pub(crate) fn extrusion(
    scope: &DesignParameterScope,
    profile: ProfileRef,
    travel: ExtrudeTravel,
) -> Extrusion<'_> {
    Extrusion {
        scope,
        feature: crate::record_ids::neutral_feature_id(scope),
        profile,
        inferred: false,
        travel,
        absent_curves: None,
        profile_places: None,
        properties: BTreeMap::new(),
    }
}

pub(crate) fn new_body(scope: &DesignParameterScope, profile: ProfileRef) -> Extrusion<'_> {
    let sides = TravelSides::One(distance(1.0));
    extrusion(
        scope,
        profile,
        travel(DesignExtrudeOperation::NewBody, sides),
    )
}

pub(crate) fn prologue(
    extent: DesignExtrudeExtent,
    start: DesignExtrudeStart,
) -> DesignExtrudePrologue {
    DesignExtrudePrologue::ReferenceAware {
        reference: None,
        common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
            operation: DesignExtrudeOperation::NewBody,
            operation_offset: 0,
            direction_face_extend_values: [1, 2],
            side_extent_discriminators: [0, 0],
            side_extent_discriminator_offsets: [0, 0],
            direction_face_extend_offsets: [0, 0],
            direction_reversed: false,
            direction_reversed_offset: 0,
            solid_operation: true,
            solid_operation_offset: 0,
            start,
            start_offset: 0,
        },
        first_side_target_ordinal: None,
        distance_tail: None,
        opaque_distance_word: None,
        extent,
    }
}

pub(crate) fn group(
    scope: u32,
    record: u32,
    members: &[u32],
    role: DesignConstructionOperandRole,
) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        scope_reference_ordinal: record - 90,
        byte_offset: 900,
        class_tag: "317".to_owned().try_into().unwrap(),
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(921, 971))
            .unwrap(),
        role_offset: 953,
        paired_class_tag: "318".to_owned().try_into().unwrap(),
        paired_byte_offset: 1000,
        ..crate::design::test_support::operand_group_draft(
            format!("{STREAM}:group#{record}"),
            scope,
            record,
            crate::design::test_support::located_members(members, 926),
            role,
        )
    })
    .unwrap()
}

pub(crate) fn profile_group(scope: u32, record: u32) -> DesignConstructionOperandGroup {
    let role = DesignConstructionOperandRole::ExtrudeProfile;
    group(scope, record, &[record + 1], role)
}

pub(crate) fn parameter(record: u32, role: &str, unit: &str, value: f64) -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:parameter#{record}"),
        byte_offset: 0,
        class_tag: "000".to_owned().try_into().unwrap(),
        record_index: record,
        source_ordinal: 0,
        source: DesignParameterSource::new(role.into(), Some(0), None).unwrap(),
        expression: value.to_string(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(RecordedValue {
            value: unit.to_owned(),
            offset: 70,
        }),
        name: role.into(),
        name_offset: 80,
        evaluated_value: value,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

pub(crate) fn owner(scope: u32, record: u32) -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        byte_offset: 120,
        evaluated_value_offset: 160,
        ..crate::design::test_support::parameter_owner_wire(STREAM, scope, record)
    })
    .unwrap()
}

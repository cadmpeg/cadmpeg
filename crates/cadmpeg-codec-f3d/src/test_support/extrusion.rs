// SPDX-License-Identifier: Apache-2.0
//! Extrusions that tests hand to the resolvers.

use std::collections::BTreeMap;

use crate::design::profiles::ProfileRef;

use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::{Located, RecordedValue};
use crate::records::parameters::{
    DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
    DesignParameterSource,
};
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
    DesignConstructionOperandRole,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// An end at `length` that no draft changes.
pub(crate) fn distance(length: f64) -> TravelEnd {
    TravelEnd::Distance {
        length,
        drafted: false,
    }
}

/// A travel from the plane of the profile along its normal.
pub(crate) fn travel(operation: DesignExtrudeOperation, sides: TravelSides) -> ExtrudeTravel {
    ExtrudeTravel {
        operation,
        reversed: Some(false),
        start: TravelStart::ProfilePlane,
        sides,
    }
}

/// A shifted prologue from the profile plane with its operation field at
/// `operation_offset`.
pub(crate) fn shifted_prologue(
    operation: DesignExtrudeOperation,
    operation_offset: u64,
    direction_reversed: bool,
    solid_operation: bool,
) -> DesignExtrudePrologue {
    DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation,
        operation_offset,
        direction_face_extend_values: [1, 2],
        side_extent_discriminators: [1, 0],
        side_extent_discriminator_offsets: [0, 0],
        extent: None,
        direction_face_extend_offsets: [0, 0],
        direction_reversed,
        direction_reversed_offset: 0,
        solid_operation,
        solid_operation_offset: 0,
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: 0,
    }
}

/// The extrusion of `profile` that `scope` states.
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
        properties: BTreeMap::new(),
    }
}

/// An extrusion of `profile` by one millimeter to a new body.
pub(crate) fn new_body(scope: &DesignParameterScope, profile: ProfileRef) -> Extrusion<'_> {
    let sides = TravelSides::One(distance(1.0));
    extrusion(
        scope,
        profile,
        travel(DesignExtrudeOperation::NewBody, sides),
    )
}

/// The prologue of a new body from its profile plane along its normal.
pub(crate) fn prologue(
    extent: DesignExtrudeExtent,
    start: DesignExtrudeStart,
) -> DesignExtrudePrologue {
    DesignExtrudePrologue::ReferenceAware {
        reference: None,
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: 0,
        direction_face_extend_values: [1, 2],
        side_extent_discriminators: [0, 0],
        side_extent_discriminator_offsets: [0, 0],
        first_side_target_ordinal: None,
        distance_tail: None,
        opaque_distance_word: None,
        extent,
        direction_face_extend_offsets: [0, 0],
        direction_reversed: false,
        direction_reversed_offset: 0,
        solid_operation: true,
        solid_operation_offset: 0,
        start,
        start_offset: 0,
    }
}

/// The group of `members` at `record` of the scope at `scope`.
pub(crate) fn group(
    scope: u32,
    record: u32,
    members: &[u32],
    role: DesignConstructionOperandRole,
) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: format!("{STREAM}:group#{record}"),
        scope_record_index: scope,
        scope_reference_ordinal: record - 90,
        record_index: record,
        byte_offset: 900,
        class_tag: "317".to_owned().try_into().unwrap(),
        members: members
            .iter()
            .zip((926..).step_by(11))
            .map(|(value, offset)| Located {
                value: *value,
                offset,
            })
            .collect(),
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 921,
                opaque_index: 1,
                opaque_index_offset: 971,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 975,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: role,
        role_offset: 953,
        paired_class_tag: "318".to_owned().try_into().unwrap(),
        paired_byte_offset: 1000,
    })
    .unwrap()
}

/// The group at `record` that holds the profile of the scope at `scope`.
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

/// The record by which the scope at `scope` owns the parameter that follows it.
pub(crate) fn owner(scope: u32, record: u32) -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#{record}"),
        byte_offset: 120,
        frame_length: 104,
        class_tag: "292".to_owned().try_into().unwrap(),
        record_index: record,
        scope_record_index: scope,
        local_ordinal: 0,
        evaluated_value: 0.2,
        evaluated_value_offset: 160,
        parameter_record_index: record + 1,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: record + 2,
    })
    .unwrap()
}

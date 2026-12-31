// SPDX-License-Identifier: Apache-2.0
//! The placement, owner and companion that the annotation-frame fixtures share.

use cadmpeg_f3d_native::records::identity::DesignEntityId;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};

pub(super) const STREAM: &str = "f3d:A";
pub(super) const SKETCH_ENTITY: u32 = 100;
pub(super) const PARAMETER: u32 = 20;
pub(super) const OWNER: u32 = 21;
pub(super) const COMPANION: u32 = 22;

pub(super) fn class_tag(tag: &str) -> DesignClassTag {
    DesignClassTag::try_from(tag.to_owned()).unwrap()
}

pub(super) fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        display_name: None,
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: DesignEntityId::try_from(format!("0_{SKETCH_ENTITY}")).unwrap(),
        visibility: None,
        class_tag: class_tag("356"),
        record_index: 11,
        paired_class_tag: class_tag("259"),
    }
}

pub(super) fn owner(evaluated_value: f64) -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(evaluated_value).unwrap(),
        parameter_record_index: PARAMETER,
        companion_record_index: COMPANION,
        ..crate::design::test_support::parameter_owner_wire(STREAM, 10, OWNER)
    })
    .unwrap()
}

pub(super) fn companion() -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
        format!("{STREAM}:design-parameter-companion#{COMPANION}"),
        0,
        class_tag("408"),
        COMPANION,
        OWNER,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
}

/// An annotation frame of [`owner`] that measures `records`, given in
/// ascending order after the null locus, and returns `returned`.
pub(super) fn annotation_frame(
    annotation_bytes: Vec<u8>,
    records: [u32; 2],
    returned: [u32; 2],
) -> cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame {
    use cadmpeg_f3d_native::records::dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
        DesignDimensionAnnotationOperand,
    };

    const ANNOTATION: u64 = 74;
    let operand = |index: u32, at: u64| DesignDimensionAnnotationOperand {
        geometry_record_index: std::num::NonZeroU32::new(index),
        geometry_reference_offset: at + 1,
        role: 1,
        role_offset: at + 11,
    };
    let owner_reference_at =
        ANNOTATION + cadmpeg_core::decode::u64_from_index(annotation_bytes.len()) + 1;
    let paired_at = owner_reference_at + 100;
    DesignDimensionAnnotationFrame::try_new(DesignDimensionAnnotationFrameDraft {
        id: format!("{STREAM}:design-dimension-annotation-frame#14"),
        companion_record_index: None,
        governing_companion_record_index: COMPANION,
        byte_offset: 0,
        class_tag: class_tag("256"),
        record_index: 14,
        frame_length: paired_at,
        operands: vec![
            operand(0, 24),
            operand(records[0], 39),
            operand(records[1], 54),
        ],
        entity_genesis: None,
        metadata_absent: false,
        annotation_bytes,
        annotation_byte_offset: ANNOTATION,
        governing_owner_record_index: OWNER,
        governing_owner_reference_offset: owner_reference_at,
        return_members: returned
            .into_iter()
            .zip([owner_reference_at + 15, owner_reference_at + 26])
            .map(
                |(value, offset)| cadmpeg_f3d_native::records::identity::Located {
                    value: std::num::NonZeroU32::new(value).unwrap(),
                    offset,
                },
            )
            .collect(),
        paired_class_tag: class_tag("257"),
        paired_byte_offset: paired_at,
        owner_reference: SKETCH_ENTITY,
        owner_reference_offset: paired_at + 20,
    })
    .unwrap()
}

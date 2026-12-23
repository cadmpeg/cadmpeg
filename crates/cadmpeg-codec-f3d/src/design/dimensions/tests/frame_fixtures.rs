// SPDX-License-Identifier: Apache-2.0
//! The placement, owner and companion that the annotation-frame fixtures share.

use crate::records::identity::DesignEntityId;
use crate::records::parameters::{
    DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_placement::{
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

/// The placement of sketch entity [`SKETCH_ENTITY`] under scope `10`.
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
        id: format!("{STREAM}:design-parameter-owner#{OWNER}"),
        byte_offset: 0,
        frame_length: 104,
        class_tag: class_tag("292"),
        record_index: OWNER,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value,
        evaluated_value_offset: 40,
        parameter_record_index: PARAMETER,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: COMPANION,
    })
    .unwrap()
}

/// The companion of [`owner`], before a payload is bound to it.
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

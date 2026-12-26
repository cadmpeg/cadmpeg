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
        evaluated_value,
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

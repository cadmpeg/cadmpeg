// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeMeasurement, DesignExtrudeSideControls,
};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::test_support::typed_reference_scopes::{parse, typed_scope_frame};

/// A two-sided through-all extrusion with target option `1`, a taper of each
/// side, and the control words `controls`.
fn tapered(controls: [u32; 2], typed: bool) -> Stated {
    let mut stored = stored(to(DesignExtrudeExtent::TwoSidedThroughAll));
    let Some(DesignExtrudePrologue::ReferenceAware {
        direction_face_extend_values,
        side_extent_discriminators,
        side_extent_discriminator_offsets,
        distance_tail,
        ..
    }) = &mut stored.extrude_prologue
    else {
        panic!("reference-aware prologue")
    };
    *direction_face_extend_values = [2, 1];
    *side_extent_discriminators = [4, 4];
    *side_extent_discriminator_offsets = [77, 90];
    *distance_tail = Some(DesignExtrudeDistanceTail {
        target_option: 1,
        target_option_offset: 86,
        measurement: DesignExtrudeMeasurement::Sided,
        measurement_offset: 112,
    });
    let [first, second] = controls;
    stored.extrude_side_controls = (controls != [0, 0]).then_some(DesignExtrudeSideControls {
        first,
        second_prefix: 0,
        second,
        shape_target: None,
    });
    let scope = if typed {
        let mut scope = parse(&typed_scope_frame(5, "Extrude")).expect("a typed scope");
        scope.id = format!("{STREAM}:design-parameter-scope#0");
        let DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() else {
            panic!("an Extrude scope")
        };
        *slot = Some(stored);
        scope
    } else {
        extrusion(stored)
    };
    let document = angle(with(scope), "TaperAngle", 0.1);
    angle(document, "Side2TaperAngle", 0.2).stated()
}

fn assert_tapers(stated: &Stated) {
    assert_eq!(limits(stated), (&Limit::ThroughAll, &Limit::ThroughAll));
    assert_eq!(
        extrude(stated).draft,
        Some(ExtrudeDraft {
            end: Some(negated(0)),
            start: Some(negated(1)),
            neutral: Some(DraftNeutral::Origin),
            holes: Some(HoleDraft::WithRegion),
        })
    );
    assert_eq!(
        extrude(stated)
            .native_options
            .get(&cadmpeg_ir::codec_name!("f3d:through_all_target_option")),
        Some(&NativeOption::Integer(Dimension::Literal(1)))
    );
}

/// Only control word `2` of both sides in the plain reference spelling settles
/// the reading.
#[test]
fn target_option_one_keeps_both_tapers_and_charges_the_open_controls() {
    for (controls, typed, assumed) in [
        ([2, 2], false, false),
        ([2, 2], true, true),
        ([0, 0], false, true),
        ([2, 0], false, true),
        ([0, 2], false, true),
    ] {
        let stated = tapered(controls, typed);
        assert_tapers(&stated);
        assert_eq!(
            stated.noted(F3dLossCode::FeatureExtrudeThroughAllControlsAssumed),
            assumed,
            "{controls:?} {typed}"
        );
    }
}

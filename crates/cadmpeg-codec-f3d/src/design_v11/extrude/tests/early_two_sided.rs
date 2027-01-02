// SPDX-License-Identifier: Apache-2.0
//! The early distance-only prologue with a second distance.

use super::*;

fn early(against_reference_offset: Option<u64>) -> Document {
    let mut stored = stored(DISTANCE);
    stored.extrude_prologue = Some(DesignExtrudePrologue::LegacyDistance {
        prefix_zero_offset: None,
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: 21,
        extent_kind_offset: 25,
        direction_reversed: false,
        direction_reversed_offset: 29,
        solid_operation: true,
        solid_operation_offset: 30,
        against_reference_offset,
    });
    length(with(extrusion(stored)), "AlongDistance", 8.0)
}

#[test]
fn the_second_distance_ends_the_side_against_the_profile_normal() {
    let stated = length(early(Some(57)), "AgainstDistance", 5.0).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert_eq!(reversed(&stated), Some(false));
    assert_eq!(
        limits(&stated),
        (&Limit::Amount(parameter(1)), &Limit::Amount(parameter(0)))
    );
}

#[test]
fn one_taper_of_two_sides_is_charged() {
    let code = F3dLossCode::FeatureExtrudeSecondSideTaperAssumed;
    for (against, taper, assumed) in [
        (Some(57), 0.1, true),
        (Some(57), 0.0, false),
        (None, 0.1, false),
    ] {
        let mut document = early(against);
        if against.is_some() {
            document = length(document, "AgainstDistance", 5.0);
        }
        let stated = angle(document, "TaperAngle", taper).stated();
        assert_eq!(charged(&stated, code), assumed, "{against:?} {taper}");
    }
}

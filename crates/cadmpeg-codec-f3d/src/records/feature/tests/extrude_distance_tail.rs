// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeMeasurement, DesignExtrudePrologue,
};
use cadmpeg_core::serde_erase::json;

fn symmetric(extent: &str, measurement: &str) -> String {
    format!(
        r#"{{"layout":"reference_aware","reference":null,"operation":"new_body","operation_offset":28229,"direction_face_extend_values":[3,1],"side_extent_discriminators":[1,0],"side_extent_discriminator_offsets":[28308,28321],"distance_tail":{{"target_option":1,"target_option_offset":28317,"measurement":"{measurement}","measurement_offset":28343}},"extent":"{extent}","direction_face_extend_offsets":[28233,28237],"direction_reversed":false,"direction_reversed_offset":28241,"solid_operation":true,"solid_operation_offset":28242,"start":"profile_plane","start_offset":28243}}"#
    )
}

#[test]
fn a_distance_tail_round_trips_with_its_prologue() {
    let prologue: DesignExtrudePrologue =
        serde_json::from_str(&symmetric("symmetric_distance", "each_side")).unwrap();
    assert_eq!(
        prologue.distance_tail(),
        Some(DesignExtrudeDistanceTail {
            target_option: 1,
            target_option_offset: 28317,
            measurement: DesignExtrudeMeasurement::EachSide,
            measurement_offset: 28343,
        })
    );
    let again: DesignExtrudePrologue =
        serde_json::from_str(&json::to_string(&prologue).unwrap()).unwrap();
    assert_eq!(again, prologue);
}

#[test]
fn a_measurement_word_must_agree_with_the_extent() {
    for (extent, measurement) in [
        ("symmetric_distance", "sided"),
        ("two_sided_distance", "each_side"),
        ("two_sided_distance", "whole_travel"),
    ] {
        assert!(
            serde_json::from_str::<DesignExtrudePrologue>(&symmetric(extent, measurement)).is_err(),
            "{extent} {measurement}"
        );
    }
    assert!(serde_json::from_str::<DesignExtrudePrologue>(&symmetric(
        "two_sided_distance",
        "sided"
    ))
    .is_ok());
}

#[test]
fn a_legacy_shifted_tail_round_trips_and_agrees_with_its_extent() {
    let stored = |extent: &str, measurement: &str, option: u32| {
        serde_json::from_str::<DesignExtrudePrologue>(&format!(
            r#"{{"layout":"legacy_shifted","operation":"cut","operation_offset":27,"direction_face_extend_values":[3,2],"side_extent_discriminators":[1,0],"side_extent_discriminator_offsets":[106,110],"extent":"{extent}","distance_tail":{{"target_option":{option},"target_option_offset":115,"measurement":"{measurement}","measurement_offset":131}},"direction_face_extend_offsets":[31,35],"direction_reversed":false,"direction_reversed_offset":39,"solid_operation":true,"solid_operation_offset":40,"start":"profile_plane","start_offset":41}}"#
        ))
    };
    let prologue = stored("symmetric_distance", "each_side", 0).unwrap();
    assert_eq!(
        prologue.distance_tail(),
        Some(DesignExtrudeDistanceTail {
            target_option: 0,
            target_option_offset: 115,
            measurement: DesignExtrudeMeasurement::EachSide,
            measurement_offset: 131,
        })
    );
    let again: DesignExtrudePrologue =
        serde_json::from_str(&json::to_string(&prologue).unwrap()).unwrap();
    assert_eq!(again, prologue);
    assert!(stored("one_sided_distance", "sided", 7).is_ok());
    for (extent, measurement, option) in [
        ("symmetric_distance", "sided", 0),
        ("one_sided_distance", "sided", 0),
        ("one_sided_distance", "sided", 1),
        ("one_sided_distance", "each_side", 7),
    ] {
        assert!(
            stored(extent, measurement, option).is_err(),
            "{extent} {measurement} {option}"
        );
    }
}

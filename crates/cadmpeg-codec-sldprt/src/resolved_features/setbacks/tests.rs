//! The points that the parameter objects of a stream write, and the features they belong to.

use super::{draft_points, measured_lengths, of_feature, of_objects, MeasuredLength, HEADER};
use crate::layout::extrusion_displayed_dimension_points as displayed;
use crate::layout::extrusion_draft_dimension_points as layout;

#[test]
fn a_feature_owns_the_parameters_numbered_between_the_feature_before_it_and_itself() {
    let length = |object, x| MeasuredLength {
        name: "D1".into(),
        object,
        start: [x, 0.0, 0.0],
        end: [x + 1.0, 0.0, 0.0],
        value: 1.0,
    };
    let lengths = [length(40, 0.0), length(52, 1.0), length(60, 2.0)];
    assert_eq!(of_feature(&lengths, "D1", 50, 54), Some(&lengths[1]));
    assert_eq!(of_feature(&lengths, "D2", 50, 54), None);
    assert_eq!(of_feature(&lengths, "D1", 52, 54), None);
    assert_eq!(of_feature(&lengths, "D1", 30, 54), None);
    let repeated = [length(52, 1.0), length(52, 1.0)];
    assert_eq!(of_feature(&repeated, "D1", 50, 54), Some(&repeated[0]));
}

#[test]
fn the_numbers_of_a_stream_bind_a_parameter_whatever_the_number_of_its_feature() {
    let length = |object, x| MeasuredLength {
        name: "D1".into(),
        object,
        start: [x, 0.0, 0.0],
        end: [x + 1.0, 0.0, 0.0],
        value: 1.0,
    };
    let lengths = [length(40, 0.0), length(1783, 1.0), length(1783, 1.0)];
    assert_eq!(of_objects(&lengths, "D1", &[1783]), Some(&lengths[1]));
    assert_eq!(of_objects(&lengths, "D2", &[1783]), None);
    assert_eq!(of_objects(&lengths, "D1", &[]), None);
    assert_eq!(of_objects(&lengths, "D1", &[40, 1783]), None);
}

#[test]
fn points_off_the_travel_still_fit_the_value_along_it() {
    let length = MeasuredLength {
        name: "D1".into(),
        object: 7,
        start: [0.0; 3],
        end: [0.3, 0.0, 2.0],
        value: 2.0,
    };
    assert!(!length.spans_value());
    assert!(length.fits(2.0));
}

/// The draft dimension `D3` (`extrusion_draft_dimension_points`) of the number `9`, whose wall
/// leans `lean` radians off the travel +Z at the point (0.002, 0, 0) of the profile.
fn draft_dimension(value: f64, lean: f64) -> Vec<u8> {
    let mut payload = vec![0xff, 0xfe, 0xff, 2];
    payload.extend("D3".encode_utf16().flat_map(u16::to_le_bytes));
    payload.extend(HEADER);
    let mut record = vec![0u8; layout::PROFILE_POINT + 24];
    record[layout::VALUE..layout::VALUE + 8].copy_from_slice(&value.to_le_bytes());
    record[layout::OBJECT_ID..layout::OBJECT_ID + 4].copy_from_slice(&9u32.to_le_bytes());
    let points = [
        (layout::TRAVEL_POINT, [0.002, 0.0, 0.001]),
        (
            layout::WALL_POINT,
            [0.002 + 0.001 * lean.sin(), 0.0, 0.001 * lean.cos()],
        ),
        (layout::PROFILE_POINT, [0.002, 0.0, 0.0]),
    ];
    for (field, point) in points {
        for (axis, value) in point.into_iter().enumerate() {
            let at = field + 8 * axis;
            record[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    payload.extend(record);
    payload
}

#[test]
fn a_draft_dimension_gives_the_three_points_that_enclose_its_angle() {
    let [points] = &draft_points(&draft_dimension(0.1, 0.1))[..] else {
        panic!("one draft dimension");
    };
    assert_eq!((points.name.as_str(), points.object), ("D3", 9));
    assert_eq!(points.travel, [0.002, 0.0, 0.001]);
    assert_eq!(points.profile, [0.002, 0.0, 0.0]);
    assert_eq!(draft_points(&draft_dimension(0.1, 0.0999)).len(), 1);
    assert_eq!(draft_points(&draft_dimension(0.1, 0.2)), []);
    let mut stray = draft_dimension(0.1, 0.1);
    let value_at = stray.len() - (layout::PROFILE_POINT + 24);
    stray[value_at + layout::ZERO_BEFORE_POINTS] = 1;
    assert_eq!(draft_points(&stray), []);
}

#[test]
fn a_dimension_with_its_display_in_place_gives_its_points() {
    let mut record = vec![0u8; displayed::END_POINT + 24];
    let ones = [
        displayed::DISPLAY_SCALE,
        displayed::DISPLAY_SCALE + 8,
        displayed::REPEATED_SCALE,
        displayed::REPEATED_SCALE + 8,
    ];
    let numbers = ones.into_iter().map(|at| (at, 1.0)).chain([
        (displayed::VALUE, 0.025),
        (displayed::START_POINT + 16, -0.066),
        (displayed::END_POINT + 16, -0.041),
    ]);
    for (at, value) in numbers {
        record[at..at + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    for at in [0, 4].map(|at| displayed::NAMES + at) {
        record[at..at + 3].copy_from_slice(&[0xff, 0xfe, 0xff]);
    }
    for at in [0, 4, 8].map(|at| displayed::MORE_NAMES + at) {
        record[at..at + 3].copy_from_slice(&[0xff, 0xfe, 0xff]);
    }
    record[displayed::HANDLE..displayed::HANDLE + 2].copy_from_slice(&[0x79, 0x80]);
    record[displayed::DISPLAY_FLAG] = 1;
    record[displayed::REPEATED_FLAG] = 1;
    let mut payload = vec![0xff, 0xfe, 0xff, 4];
    payload.extend("Grip".encode_utf16().flat_map(u16::to_le_bytes));
    payload.extend(HEADER);
    let value_at = payload.len();
    payload.extend(record);
    let [length] = &measured_lengths(&payload)[..] else {
        panic!("one length dimension");
    };
    assert_eq!((length.name.as_str(), length.object), ("Grip", 0));
    assert_eq!(length.start, [0.0, 0.0, -0.066]);
    assert_eq!(length.end, [0.0, 0.0, -0.041]);
    assert!(length.spans_value());
    payload[value_at + displayed::DISPLAY_FLAG] = 0;
    assert_eq!(measured_lengths(&payload), []);
}

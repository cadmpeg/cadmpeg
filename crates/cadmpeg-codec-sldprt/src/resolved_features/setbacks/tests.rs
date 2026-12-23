//! The points that the parameter objects of a stream write, and the features they belong to.

use super::{measured_lengths, of_feature, MeasuredLength, HEADER, STRING};
use crate::layout::extrusion_depth_dimension_travel as travel;

/// A length parameter object `name` of `value` metres and identifier `object`, measured from
/// `start` to `end`.
fn parameter(name: &str, value: f64, object: u32, start: [f64; 3], end: [f64; 3]) -> Vec<u8> {
    let mut bytes = STRING.to_vec();
    bytes.push(u8::try_from(name.len()).unwrap());
    bytes.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    bytes.extend(HEADER);
    let value_at = bytes.len();
    bytes.resize(value_at + travel::DIRECTION + 24, 0);
    let mut put = |at: usize, data: &[u8]| {
        bytes[value_at + at..value_at + at + data.len()].copy_from_slice(data);
    };
    put(0, &value.to_le_bytes());
    put(travel::OBJECT_ID, &object.to_le_bytes());
    let length = (0..3).map(|axis| (end[axis] - start[axis]).powi(2));
    let length = length.sum::<f64>().sqrt();
    for axis in 0..3 {
        put(travel::START_POINT + 8 * axis, &start[axis].to_le_bytes());
        put(travel::END_POINT + 8 * axis, &end[axis].to_le_bytes());
        let direction = (end[axis] - start[axis]) / length;
        put(travel::DIRECTION + 8 * axis, &direction.to_le_bytes());
    }
    put(
        travel::DIRECTION_MARKER,
        &travel::DIRECTION_MARKER_VALUE.to_le_bytes(),
    );
    bytes
}

#[test]
fn a_length_parameter_gives_the_points_it_is_measured_between() {
    let (start, end) = ([0.115, -0.011, 0.0], [0.117, -0.011, 0.0]);
    let mut payload = vec![0x5a; 7];
    payload.extend(parameter("D1", 0.002, 52, start, end));
    // The points of this one do not lie apart by its value.
    payload.extend(parameter("D2", 0.005, 53, start, end));
    payload.extend([0; 16]);
    assert_eq!(
        measured_lengths(&payload),
        [MeasuredLength {
            name: "D1".into(),
            object: 52,
            start,
            end,
        }]
    );
}

#[test]
fn a_feature_owns_the_parameters_numbered_between_the_feature_before_it_and_itself() {
    let length = |object, x| MeasuredLength {
        name: "D1".into(),
        object,
        start: [x, 0.0, 0.0],
        end: [x + 1.0, 0.0, 0.0],
    };
    let lengths = [length(40, 0.0), length(52, 1.0), length(60, 2.0)];
    assert_eq!(of_feature(&lengths, "D1", 50, 54), Some(&lengths[1]));
    assert_eq!(of_feature(&lengths, "D2", 50, 54), None);
    assert_eq!(of_feature(&lengths, "D1", 52, 54), None);
    // Two parameters of the name with other points name none; a repeated one is one.
    assert_eq!(of_feature(&lengths, "D1", 30, 54), None);
    let repeated = [length(52, 1.0), length(52, 1.0)];
    assert_eq!(of_feature(&repeated, "D1", 50, 54), Some(&repeated[0]));
}

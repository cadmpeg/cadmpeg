//! The travel that an extrusion depth dimension stores after its value.

use super::super::{common_travel, depth_dimension_travel};
use crate::layout::extrusion_depth_dimension_travel as dimension;
use crate::layout::extrusion_depth_dimension_travel_extra_zero as extra;

const VALUE: usize = 4;
const DOWN: [f64; 3] = [0.0, 0.0, -1.0];
const UP: [f64; 3] = [0.0, 0.0, 1.0];

fn put(payload: &mut [u8], field: usize, values: &[f64]) {
    for (index, value) in values.iter().enumerate() {
        let at = VALUE + field + index * size_of::<f64>();
        payload[at..at + size_of::<f64>()].copy_from_slice(&value.to_le_bytes());
    }
}

/// A 5 mm depth dimension at `VALUE` whose points run from the profile
/// plane at (10, 10, 0) mm to `end`, with the unit `direction`.
fn stored(end: [f64; 3], direction: [f64; 3]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.resize(VALUE, 0xaa);
    payload.resize(VALUE + dimension::DIRECTION + 3 * size_of::<f64>(), 0);
    put(&mut payload, dimension::VALUE, &[0.005]);
    payload[VALUE + dimension::OBJECT_ID] = 0x27;
    put(&mut payload, dimension::START_POINT, &[0.01, 0.01, 0.0]);
    put(&mut payload, dimension::END_POINT, &end);
    let marker = VALUE + dimension::DIRECTION_MARKER;
    payload[marker..marker + 2].copy_from_slice(&1_u16.to_le_bytes());
    put(&mut payload, dimension::DIRECTION, &direction);
    payload
}

#[test]
fn a_depth_dimension_stores_the_unit_travel_from_its_start_point_to_its_end_point() {
    let payload = stored([0.01, 0.01, -0.005], DOWN);
    assert_eq!(depth_dimension_travel(&payload, VALUE), Some(DOWN));
    let payload = stored([0.01, 0.01, 0.005], UP);
    assert_eq!(depth_dimension_travel(&payload, VALUE), Some(UP));
}

/// An edit of the depth writes the value and keeps the points.
#[test]
fn an_edited_depth_keeps_the_stored_travel() {
    let mut payload = stored([0.01, 0.01, -0.005], DOWN);
    put(&mut payload, dimension::VALUE, &[0.006]);
    assert_eq!(depth_dimension_travel(&payload, VALUE), Some(DOWN));
}

#[test]
fn a_dimension_without_the_depth_form_stores_no_travel() {
    let mut sketch = stored([0.01, 0.01, -0.005], DOWN);
    sketch[VALUE + 29] = 1;
    assert_eq!(depth_dimension_travel(&sketch, VALUE), None);

    let mut unmarked = stored([0.01, 0.01, -0.005], DOWN);
    unmarked[VALUE + dimension::DIRECTION_MARKER] = 0;
    assert_eq!(depth_dimension_travel(&unmarked, VALUE), None);

    let coincident = stored([0.01, 0.01, 0.0], DOWN);
    assert_eq!(depth_dimension_travel(&coincident, VALUE), None);

    let against = stored([0.01, 0.01, -0.005], UP);
    assert_eq!(depth_dimension_travel(&against, VALUE), None);

    let truncated = stored([0.01, 0.01, -0.005], DOWN);
    let truncated = &truncated[..truncated.len() - 1];
    assert_eq!(depth_dimension_travel(truncated, VALUE), None);
}

#[test]
fn lanes_that_store_a_travel_must_agree() {
    assert_eq!(common_travel(&[Some(UP), None, Some(UP)]), Some(UP));
    assert_eq!(common_travel(&[Some(UP), Some(DOWN)]), None);
    assert_eq!(common_travel(&[None, None]), None);
}

/// Seventeen zero bytes can stand before the points; the record layout
/// `extrusion_depth_dimension_travel_extra_zero` gives the later fields.
#[test]
fn a_depth_dimension_can_write_one_more_zero_before_its_points() {
    let mut payload = Vec::new();
    payload.resize(VALUE, 0xaa);
    payload.resize(VALUE + extra::DIRECTION + 3 * size_of::<f64>(), 0);
    put(&mut payload, extra::VALUE, &[0.005]);
    payload[VALUE + extra::OBJECT_ID] = 0x27;
    put(&mut payload, extra::START_POINT, &[0.01, 0.01, 0.0]);
    put(&mut payload, extra::END_POINT, &[0.01, 0.01, -0.005]);
    let marker = VALUE + extra::DIRECTION_MARKER;
    payload[marker..marker + 2].copy_from_slice(&1_u16.to_le_bytes());
    put(&mut payload, extra::DIRECTION, &DOWN);
    assert_eq!(depth_dimension_travel(&payload, VALUE), Some(DOWN));
    // Eighteen zero bytes before the points are not a stated layout.
    payload.insert(VALUE + extra::ZERO_BEFORE_POINTS, 0);
    assert_eq!(depth_dimension_travel(&payload, VALUE), None);
}

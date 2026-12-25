//! The travel that an extrusion depth dimension stores after its value.

use super::super::common_travel;

const DOWN: [f64; 3] = [0.0, 0.0, -1.0];
const UP: [f64; 3] = [0.0, 0.0, 1.0];

#[test]
fn lanes_that_store_a_travel_must_agree() {
    assert_eq!(common_travel(&[Some(UP), None, Some(UP)]), Some(UP));
    assert_eq!(common_travel(&[Some(UP), Some(DOWN)]), None);
    assert_eq!(common_travel(&[None, None]), None);
}

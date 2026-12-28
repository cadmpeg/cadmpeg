//! Tests for the axis of a revolution that a walked sketch line gives.

use super::walked_input;
use crate::carchive::reader::WalkedLine;
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn the_line_that_every_lane_holds_is_the_axis() {
    let line = |held| WalkedLine {
        at: 70,
        sketch: 8,
        slot: 2,
        held: crate::axis_tail::AxisTail::of(held),
    };
    let held = [0.005, 0.01, 0.0, 0.02, 0.0, 1.0, 0.0];
    let input = walked_input([(line(held), None), (line(held), None)].into_iter()).unwrap();
    let axis = input.axis.unwrap();
    assert_eq!(axis.origin.get(), Point3::new(10.0, 0.0, 20.0));
    assert_eq!(Vector3::from(axis.direction), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(input.line, Some(2));
    assert_eq!(
        input.axis_end.map(cadmpeg_ir::scalar::FinitePoint3::get),
        Some(Point3::new(10.0, 5.0, 20.0))
    );

    let other = [0.005, 0.01, 0.0, 0.03, 0.0, 1.0, 0.0];
    assert!(walked_input([(line(held), None), (line(other), None)].into_iter()).is_none());
    assert!(walked_input(std::iter::empty()).is_none());
}

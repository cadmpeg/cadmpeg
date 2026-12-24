// SPDX-License-Identifier: Apache-2.0

use super::{is_linear, BlendRails, StraightEdge};
use crate::math::Point3;

const RESOLUTION: f64 = 1.0e-5;
const LENGTH: f64 = 10.0;

/// Places at each millimetre of the edge, up to `reach`, at the distance that
/// `radius` gives for the fraction of the edge.
fn places(reach: u8, radius: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
    (0..=reach)
        .map(|step| (f64::from(step), radius(f64::from(step) / LENGTH)))
        .collect()
}

#[test]
fn a_distance_is_linear_only_along_the_whole_edge_and_where_it_changes() {
    let linear = |t: f64| 1.0 + 2.0 * t;
    assert!(is_linear(&places(10, linear), LENGTH, RESOLUTION));
    assert!(!is_linear(&places(9, linear), LENGTH, RESOLUTION));
    assert!(!is_linear(&places(10, |_| 2.0), LENGTH, RESOLUTION));
    let smooth = |t: f64| 1.0 + 2.0 * t * t * (3.0 - 2.0 * t);
    assert!(!is_linear(&places(10, smooth), LENGTH, RESOLUTION));
    assert!(!is_linear(&[], LENGTH, RESOLUTION));
}

#[test]
fn an_edge_without_a_length_is_no_straight_edge() {
    let point = Point3::new(1.0, 2.0, 3.0);
    assert!(StraightEdge::new(point, point).is_none());
    assert!(StraightEdge::new(point, Point3::new(f64::NAN, 0.0, 0.0)).is_none());
    assert!(StraightEdge::new(point, Point3::new(1.0, 2.0, 4.0)).is_some());
}

#[test]
fn a_face_of_the_cube_has_the_four_faces_beside_it() {
    let geometry = crate::examples::unit_cube().unwrap().geometry;
    let rails = BlendRails::new(&geometry);
    let named = |name: &str| {
        let mut faces = geometry.faces.iter().map(|face| &face.id);
        faces.find(|id| id.as_str().ends_with(name)).unwrap()
    };
    let right = named("#right");
    let beside = rails.neighbors(right);
    assert_eq!(beside.len(), 4);
    assert!(!beside.contains(right) && !beside.contains(named("#left")));
    assert!(rails.plane(right).is_some());
}

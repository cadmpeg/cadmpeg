// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::FRAC_PI_2;

use crate::design::ops::shared::Interpolation;
use crate::eval::blend_rails::tests::{
    along_arc, assert_proven, beside_cylinder, cylinder, in_cylinder, linear, named, turned, Case,
    AROUND, LENGTH, RESOLUTION, Z,
};
use crate::eval::blend_rails::{BlendRails, Unproven};
use crate::math::Point3;

/// The edge of `case` starts and ends at `ends`, and its blend proves the
/// linear radius from 2 to 1 on it.
fn assert_replaced(case: Case, ends: [Point3; 2]) {
    let geometry = case.geometry();
    let rails = BlendRails::new(&geometry);
    let [blend, front, top, bottom, back] =
        ["#right", "#front", "#top", "#bottom", "#back"].map(|name| named(&geometry, name));
    // The order of the two sides does not matter.
    for sides in [[front, top], [top, front]] {
        let edge = rails.replaced_edge(blend, sides, [bottom, back], RESOLUTION);
        let edge = edge.unwrap().unwrap();
        assert!(edge.start().distance(ends[0]) < 1.0e-9);
        assert!(edge.end().distance(ends[1]) < 1.0e-9);
        let proof = rails.prove([blend], edge, RESOLUTION).unwrap();
        assert_proven(proof, &Interpolation::Linear, [2.0, 1.0]);
    }
}

#[test]
fn a_plane_and_a_cylinder_along_it_meet_in_the_line_beside_the_blend() {
    let ends = [0.0, LENGTH].map(|y| Point3::new(AROUND, y, 0.0));
    assert_replaced(beside_cylinder(linear), ends);
}

#[test]
fn a_plane_across_a_cylinder_meets_it_in_an_arc_beside_the_blend() {
    let ends = [0.0, FRAC_PI_2].map(|angle| turned(AROUND, angle, 0.0));
    let case = along_arc(cylinder(Z), FRAC_PI_2, linear, in_cylinder);
    assert_replaced(case, ends);
}

#[test]
fn an_edge_ends_only_at_planar_faces() {
    let mut case = beside_cylinder(linear);
    case.ends[0] = cylinder(Z);
    let geometry = case.geometry();
    let rails = BlendRails::new(&geometry);
    let [blend, front, top, bottom, back] =
        ["#right", "#front", "#top", "#bottom", "#back"].map(|name| named(&geometry, name));
    let edge = rails.replaced_edge(blend, [front, top], [bottom, back], RESOLUTION);
    assert_eq!(edge.unwrap().unwrap_err(), Unproven::EndUnread);
}

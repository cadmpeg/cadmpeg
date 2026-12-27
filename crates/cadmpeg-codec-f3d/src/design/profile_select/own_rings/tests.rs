// SPDX-License-Identifier: Apache-2.0

use super::sole_region;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::tests::resolution_rules::circle_entity;
use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::test_support::empty_sketch;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::Point2;
use std::f64::consts::{PI, TAU};

/// The range of the one use that the pieces of a circle become.
fn whole(pieces: &[([f64; 2], bool)]) -> Option<[f64; 2]> {
    let sketch = empty_sketch(SketchId::mint("synthetic:test:sketch#whole").unwrap());
    let circle = circle_entity(&sketch.id, "circle", Point2::new(0.0, 0.0), 2.0);
    let ring: Vec<_> = pieces
        .iter()
        .map(|(range, reversed)| SketchProfileBoundaryUse {
            entity: circle.id().clone(),
            parameter_range: DirectedParameterRange::new(*range).unwrap(),
            reversed: *reversed,
        })
        .collect();
    let region = SketchProfileRegion::trimmed(ring, Vec::new()).unwrap();
    let entities = [circle];
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = sole_region(
        &[region],
        &sketch,
        &entities,
        1.0e-7,
        &ProfileGeometryWork::new(),
    )?
    else {
        panic!("a trimmed region");
    };
    let [use_] = outer_boundary.as_slice() else {
        panic!("one use");
    };
    Some(use_.parameter_range.endpoints())
}

#[test]
fn pieces_of_a_circle_join_only_when_they_follow_each_other_around_it() {
    assert_eq!(
        whole(&[([0.0, PI], false), ([PI, TAU], false)]),
        Some([0.0, TAU])
    );
    assert_eq!(
        whole(&[([PI, TAU], false), ([0.0, PI], false)]),
        Some([0.0, TAU])
    );
    assert_eq!(whole(&[([0.0, 1.0], false), ([5.0, TAU], false)]), None);
    assert_eq!(whole(&[([0.0, PI], false), ([PI, TAU], true)]), None);
    assert_eq!(whole(&[([0.0, 4.0], false), ([PI, TAU], false)]), None);
}

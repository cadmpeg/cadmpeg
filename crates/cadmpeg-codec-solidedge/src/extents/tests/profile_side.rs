// SPDX-License-Identifier: Apache-2.0
//! The side of its axis on which the profile of a revolve lies.

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;

use super::super::{profile_of_selection, towards_normal};
use super::{
    bar, codes, design_errors, revolution, revolution_of, revolve_of, sweep, Slot, EPS_VALUE,
};
use crate::test_support::Member2d;

#[test]
fn a_construction_curve_shows_no_side_of_the_axis() {
    let result = revolution(2.0, Slot::Dim(FRAC_PI_2), [0.0; 3]);
    let revolve = revolve_of(&result);
    let axis = revolve.axis.as_ref().unwrap().resolved.as_ref().unwrap();
    let mut ir = result.ir().clone();
    let mut mark = ir.design.sketch_entities[0].clone();
    let sketch = mark.sketch.clone();
    mark.id = SketchEntityId::mint("solidedge:test:sketch-entity#mark").unwrap();
    let at = |v| FinitePoint2::new(Point2::new(-10.0, v)).unwrap();
    mark.definition = EntityDefinition::Free(PlanarCurve::Line {
        start: at(0.0),
        end: at(20.0),
    });
    let mut side = |construction| {
        mark.construction = construction;
        ir.design.sketch_entities.truncate(1);
        ir.design.sketch_entities.push(mark.clone());
        let profile = profile_of_selection(&ir, &sketch, &revolve.profile).unwrap();
        towards_normal(axis, &profile, false)
    };
    assert_eq!(side(Some(true)), Ok((-1.0, None)));
    assert!(side(None).is_err());
}

#[test]
fn a_spline_with_poles_on_both_sides_leaves_the_side_to_the_other_curves() {
    const POLES: [[f64; 2]; 4] = [[0.01, 0.02], [-0.001, 0.02], [-0.001, 0.0], [0.01, 0.0]];
    const KNOTS: [(u32, f64); 2] = [(4, 0.0), (4, 1.0)];
    let profile = [bar()[0], Member2d::Spline(&POLES, &KNOTS)];
    for turn in [FRAC_PI_2, TAU] {
        let result = revolution_of(&profile, 2.0, Slot::Dim(turn), [0.0; 3]);
        assert!((sweep(revolve_of(&result)) + turn).abs() <= EPS_VALUE);
        assert!(codes(&result).contains(&"feature.revolve-sense-assumed".to_owned()));
        assert_eq!(design_errors(&result), Vec::<String>::new());
    }
}

#[test]
fn a_full_turn_reads_where_no_curve_shows_a_side_of_the_axis() {
    const POLES: [[f64; 2]; 5] = [
        [0.0, 0.02],
        [0.01, 0.02],
        [-0.001, 0.01],
        [0.01, 0.0],
        [0.0, 0.0],
    ];
    const KNOTS: [(u32, f64); 3] = [(4, 0.0), (1, 0.5), (4, 1.0)];
    let profile = [
        Member2d::Line([0.0, 0.0, 0.0, 0.02]),
        Member2d::Spline(&POLES, &KNOTS),
    ];
    let result = revolution_of(&profile, 2.0, Slot::Dim(TAU), [0.0; 3]);
    assert!((sweep(revolve_of(&result)) - TAU).abs() <= EPS_VALUE);
    assert!(codes(&result).contains(&"feature.revolve-sense-assumed".to_owned()));
    let partial = revolution_of(&profile, 2.0, Slot::Dim(FRAC_PI_2), [0.0; 3]);
    assert!(codes(&partial).contains(&"feature.extent-unread".to_owned()));
}

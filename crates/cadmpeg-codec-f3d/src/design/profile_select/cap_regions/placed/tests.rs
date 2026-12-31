// SPDX-License-Identifier: Apache-2.0
//! Circular edges of a start section and the Sketch curves along them.

use super::{uses_along, Curve};
use crate::design::geometry::ProfileGeometryWork;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const TOLERANCE: f64 = 1.0e-6;

fn arc(start_angle: f64, end_angle: f64) -> PlanarSegment {
    PlanarSegment::Arc {
        center: Point2::new(7.0, -2.0),
        radius: PositiveLength::new(3.0).unwrap(),
        start_angle,
        end_angle,
    }
}

/// The curve, the parameters and the direction of each use along `edge`.
fn along(edge: &PlanarSegment, curves: &[PlanarSegment]) -> Option<Vec<(usize, [f64; 2], bool)>> {
    let ids = (0..curves.len())
        .map(|index| SketchEntityId::mint(format!("synthetic:test:curve#{index}")).unwrap())
        .collect::<Vec<_>>();
    let curves = ids
        .iter()
        .zip(curves)
        .map(|(id, segment)| Curve {
            id,
            segment: *segment,
        })
        .collect::<Vec<_>>();
    let work = ProfileGeometryWork::new();
    let uses = uses_along(edge, &curves, &HashSet::new(), TOLERANCE, &work)?;
    let read = uses.iter().map(|use_| {
        let index = ids.iter().position(|id| *id == use_.entity).unwrap();
        (index, use_.parameter_range.endpoints(), use_.reversed)
    });
    Some(read.collect())
}

fn assert_uses(uses: Option<Vec<(usize, [f64; 2], bool)>>, expected: &[(usize, [f64; 2], bool)]) {
    let uses = uses.unwrap();
    assert_eq!(uses.len(), expected.len(), "{uses:?}");
    for (use_, expected) in uses.iter().zip(expected) {
        assert_eq!((use_.0, use_.2), (expected.0, expected.2));
        for (read, stated) in use_.1.iter().zip(expected.1) {
            assert!((read - stated).abs() <= 1.0e-9, "{uses:?}");
        }
    }
}

#[test]
fn an_arc_keeps_the_angles_that_the_sketch_stores() {
    let stored = [arc(-3.0 * FRAC_PI_2, -PI)];
    let range = [-3.0 * FRAC_PI_2, -PI];
    assert_uses(along(&arc(FRAC_PI_2, PI), &stored), &[(0, range, false)]);
    assert_uses(along(&arc(PI, FRAC_PI_2), &stored), &[(0, range, true)]);
    let descending = [arc(-PI, -3.0 * FRAC_PI_2)];
    assert_uses(
        along(&arc(FRAC_PI_2, PI), &descending),
        &[(0, range, false)],
    );
}

#[test]
fn a_circle_runs_along_an_edge_past_its_seam() {
    let circle = [arc(0.0, TAU)];
    assert_uses(
        along(&arc(-FRAC_PI_2, FRAC_PI_2), &circle),
        &[(0, [3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2], false)],
    );
    assert_uses(
        along(&arc(1.0, 1.0 - TAU), &circle),
        &[(0, [1.0 - TAU, 1.0], true)],
    );
}

#[test]
fn several_arcs_cover_an_edge_together() {
    let curves = [arc(0.0, 1.0), arc(1.0, 3.0)];
    assert_uses(
        along(&arc(0.5, 2.0), &curves),
        &[(0, [0.5, 1.0], false), (1, [1.0, 2.0], false)],
    );
    assert!(along(&arc(0.5, 2.0), &curves[..1]).is_none());
    assert!(along(&arc(0.5, 2.0), &curves[1..]).is_none());
}

#[test]
fn the_curve_that_runs_farthest_comes_first_and_then_the_first_identifier() {
    let edge = arc(0.5, 2.0);
    let range = [0.5, 2.0];
    let curves = [arc(0.0, 1.0), arc(0.0, 3.0)];
    assert_uses(along(&edge, &curves), &[(1, range, false)]);
    let curves = [arc(0.0, 3.0), arc(0.2, 2.5)];
    assert_uses(along(&edge, &curves), &[(0, range, false)]);
}

#[test]
fn another_circle_does_not_run_along_an_edge() {
    let mut other = arc(0.0, TAU);
    if let PlanarSegment::Arc { radius, .. } = &mut other {
        *radius = PositiveLength::new(3.1).unwrap();
    }
    assert!(along(&arc(0.0, 1.0), &[other]).is_none());
}

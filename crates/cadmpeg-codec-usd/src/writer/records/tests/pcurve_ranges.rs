// SPDX-License-Identifier: Apache-2.0
//! The range on which a pcurve use is written, and its knots.
use std::f64::consts::TAU;

use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, PcurveGeometry, PcurveNurbs, TrimmedPcurve,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::PcurveUse;

use super::super::{pcurve_nurbs, use_range};

/// The spline of `(t, 2t)` for `t` from 1 to 3.
fn spline() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![1.0, 1.0, 3.0, 3.0],
            vec![Point2::new(1.0, 2.0), Point2::new(3.0, 6.0)],
            None,
            false,
        )
        .expect("a spline"),
    }
}

fn line() -> PcurveGeometry {
    PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 1.0), Point2::new(2.0, 0.0)).expect("a line"),
    )
}

fn circle() -> PcurveGeometry {
    PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            1.0,
        )
        .expect("a circle"),
    )
}

fn use_over(range: Option<[f64; 2]>) -> PcurveUse {
    PcurveUse {
        pcurve: PcurveId::mint("test:model:pcurve#use").expect("identity grammar"),
        isoparametric: None,
        parameter_range: range
            .map(|range| DirectedParameterRange::new(range).expect("a directed range")),
    }
}

/// The control points of the curve that a use of `geometry` over `stated`, or
/// over the edge range `edge`, is written as.
fn written(
    geometry: &PcurveGeometry,
    stated: Option<[f64; 2]>,
    edge: Option<[f64; 2]>,
) -> Option<Vec<[f64; 2]>> {
    let range = use_range(&use_over(stated), geometry, edge);
    pcurve_nurbs(geometry, range).map(|curve| curve.points)
}

#[test]
fn a_stated_range_outside_the_spline_is_not_written_as_the_whole_spline() {
    assert_eq!(
        written(&spline(), Some([1.5, 2.0]), None),
        Some(vec![[1.5, 3.0], [2.0, 4.0]])
    );
    assert_eq!(written(&spline(), Some([2.0, 4.0]), None), None);
}

/// The parameter of an edge that leaves the domain of the pcurve is not the
/// parameter of the pcurve.
#[test]
fn the_range_of_an_edge_bounds_a_pcurve_only_inside_its_domain() {
    let whole = Some(vec![[1.0, 2.0], [3.0, 6.0]]);
    assert_eq!(
        written(&spline(), None, Some([2.0, 1.5])),
        Some(vec![[2.0, 4.0], [1.5, 3.0]])
    );
    assert_eq!(written(&spline(), None, Some([2.0, 4.0])), whole);
    assert_eq!(written(&spline(), None, None), whole);
    assert_eq!(
        written(&line(), None, Some([2.0, 4.0])),
        Some(vec![[4.0, 1.0], [8.0, 1.0]])
    );
    assert_eq!(written(&line(), None, None), None);
}

#[test]
fn a_trim_bounds_a_use_without_a_range() {
    let trimmed = PcurveGeometry::Trimmed(
        TrimmedPcurve::try_new([1.0, 2.0], true, Box::new(line())).expect("a trimmed line"),
    );
    assert_eq!(
        written(&trimmed, None, None),
        Some(vec![[2.0, 1.0], [4.0, 1.0]])
    );
}

#[test]
fn a_pcurve_without_knots_takes_one_unit_for_each_span() {
    let knots = |geometry: PcurveGeometry, range| {
        pcurve_nurbs(&geometry, Some(range)).expect("a curve").knots
    };
    assert_eq!(knots(line(), [5.0, 9.0]), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(knots(spline(), [1.5, 2.0]), [1.5, 1.5, 2.0, 2.0]);
    // A turn stated with rounding has four arcs.
    for turn in [TAU, TAU * (1.0 + 4.0 * f64::EPSILON)] {
        assert_eq!(
            knots(circle(), [0.0, turn]),
            [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
        );
    }
}

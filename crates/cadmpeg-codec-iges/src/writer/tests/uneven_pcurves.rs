// SPDX-License-Identifier: Apache-2.0
//! What a reader that compares an edge with its parameter curve point by point
//! must not see: a curve at another pace, and a gap that only the distance from
//! the origin covers.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_RADIUS};

use crate::writer::end_gaps::end_gaps_as_tolerances;
use crate::writer::uneven_pcurves::without_uneven_pcurves;
use crate::writer::WRITER_ENDPOINT_RELATIVE_TOLERANCE;

/// The top circle as a rational spline of four arcs over `[0, 1]`.
fn spline_circle() -> PcurveGeometry {
    let r = CYLINDER_RADIUS;
    let around = [
        (r, 0.0),
        (r, r),
        (0.0, r),
        (-r, r),
        (-r, 0.0),
        (-r, -r),
        (0.0, -r),
        (r, -r),
        (r, 0.0),
    ];
    let points = around.map(|(u, v)| Point2::new(u, v)).to_vec();
    let weights = (0..around.len())
        .map(|at| if at % 2 == 0 { 1.0 } else { FRAC_1_SQRT_2 })
        .collect();
    let knots = vec![
        0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
    ];
    let poles = PcurveNurbsPoles::from_lanes(points, Some(weights)).expect("paired poles");
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(2, knots, poles, false).expect("a full circle"),
    }
}

fn exact_circle() -> PcurveGeometry {
    PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            CYLINDER_RADIUS,
        )
        .expect("a circle"),
    )
}

/// The solid cylinder whose top circle has `geometry` on the plane of its cap.
/// Neither the curve nor its use states a parameter range.
fn capped(geometry: PcurveGeometry) -> CadIr {
    let mut ir = solid_cylinder();
    let id = PcurveId::mint("test:model:pcurve#top").expect("a pcurve id");
    let topology = &mut ir.geometry;
    topology.pcurves.push(Pcurve {
        id: id.clone(),
        geometry,
        metadata: PcurveMetadata::default(),
    });
    let top = topology
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id.as_str().ends_with("#top"))
        .expect("the use on the cap");
    top.pcurves = vec![PcurveUse {
        pcurve: id,
        isoparametric: None,
        parameter_range: None,
    }];
    let edge = top.edge.clone();
    let edge = topology
        .edges
        .iter_mut()
        .find(|record| record.id == edge)
        .expect("the top edge");
    edge.carrier = EdgeCarrier::new(edge.curve().cloned(), Some([0.0, TAU])).expect("one turn");
    ir
}

#[test]
fn a_spline_without_a_stated_range_that_loses_pace_with_its_circle_is_left_out() {
    let ctx = service_decode_context();
    let uneven = capped(spline_circle());
    let written = without_uneven_pcurves(&ctx, &uneven).expect("no limit is reached");
    assert!(written.geometry.pcurves.is_empty());
    assert!((written.geometry.coedges.iter()).all(|coedge| coedge.pcurves.is_empty()));
    let even = capped(exact_circle());
    let kept = without_uneven_pcurves(&ctx, &even).expect("no limit is reached");
    assert_eq!(*kept, even);
}

#[test]
fn a_gap_that_only_the_place_of_the_body_covers_is_a_tolerance_where_the_body_moves() {
    let ctx = service_decode_context();
    let gap = 10.0 * WRITER_ENDPOINT_RELATIVE_TOLERANCE;
    let mut ir = solid_cylinder();
    let seam = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.param_range().is_some())
        .expect("the seam");
    let end = seam.param_range().expect("a range").get()[1];
    seam.carrier =
        EdgeCarrier::new(seam.curve().cloned(), Some([0.0, end - gap])).expect("a range");
    let tolerance = |ir: &CadIr| {
        let (written, losses) = end_gaps_as_tolerances(&ctx, ir).expect("no limit is reached");
        assert!(losses.is_empty(), "{losses:#?}");
        let stated = |edge: &cadmpeg_ir::topology::Edge| Some(edge.tolerance?.get());
        written.geometry.edges.iter().find_map(stated)
    };
    assert_eq!(tolerance(&ir), None);
    ir.geometry.bodies[0].transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -25.0],
    ]);
    let stated = tolerance(&ir).expect("the gap is stated");
    assert!(stated >= gap && stated < 2.0 * gap, "{stated}");
}

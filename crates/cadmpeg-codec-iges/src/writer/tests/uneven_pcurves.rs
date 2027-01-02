// SPDX-License-Identifier: Apache-2.0
//! What a reader that compares an edge with its parameter curve point by point
//! must not see: a curve at another pace.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_RADIUS};

use crate::writer::uneven_pcurves::without_uneven_pcurves;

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
    top.pcurves = vec![PcurveUse::new(id)];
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

/// The top circle as cubic arcs over `[0, TAU]` that keep its pace, with the
/// point at one knot between two compared places moved outward.
fn spiked_circle() -> PcurveGeometry {
    const ARCS: u32 = 128;
    const SPIKE: u32 = 20;
    let step = TAU / f64::from(ARCS);
    let on = |arc: u32, along: f64| {
        let angle = step * f64::from(arc);
        let r = CYLINDER_RADIUS * if arc == SPIKE { 1.1 } else { 1.0 };
        Point2::new(
            r * angle.cos() - along * r * angle.sin(),
            r * angle.sin() + along * r * angle.cos(),
        )
    };
    let mut points = vec![on(0, 0.0)];
    let mut knots = vec![0.0; 4];
    for arc in 0..ARCS {
        points.extend([
            on(arc, step / 3.0),
            on(arc + 1, -step / 3.0),
            on(arc + 1, 0.0),
        ]);
        knots.extend([step * f64::from(arc + 1); 3]);
    }
    knots.push(TAU);
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(3, knots, points, None, false).expect("a circle"),
    }
}

#[test]
fn a_spline_that_leaves_its_circle_at_a_knot_between_two_places_is_left_out() {
    let ctx = service_decode_context();
    let spiked = capped(spiked_circle());
    let written = without_uneven_pcurves(&ctx, &spiked).expect("no limit is reached");
    assert!(written.geometry.pcurves.is_empty());
}

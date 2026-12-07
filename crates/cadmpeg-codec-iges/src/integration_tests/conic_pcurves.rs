// SPDX-License-Identifier: Apache-2.0
//! Faces whose boundary states circle parameter curves across an IGES write
//! round trip.

use std::f64::consts::TAU;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::PcurveUse;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measures_agree;
use cadmpeg_test_support::solids::CYLINDER_RADIUS;

use crate::loss::IgesLossCode;
use crate::test_support::plan_at;
use crate::test_support::test_closed_cylinder::solid_cylinder;
use crate::{IgesCodec, IgesVersion};

/// The solid cylinder whose bottom and top cap boundaries each state
/// `geometry` over `[0, end]` as their parameter curve in the cap's plane,
/// whose `u` and `v` are the model x and y.
fn cylinder_with_cap_pcurves(geometry: &PcurveGeometry, end: f64) -> CadIr {
    let mut ir = solid_cylinder();
    for cap in ["bottom", "top"] {
        let id = PcurveId::mint(format!("test:model:pcurve#{cap}")).expect("identity grammar");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: geometry.clone(),
            metadata: PcurveMetadata::general(None, FiniteVector::new([0.0, end]), None),
        });
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id.as_str().ends_with(&format!("#{cap}")))
            .expect("the cap coedge");
        coedge.pcurves.push(PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        });
    }
    ir.geometry
        .pcurves
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

/// The circle of the cylinder's edges in a cap's plane, counterclockwise
/// or clockwise about the cap's normal.
fn cap_circle(counterclockwise: bool) -> PcurveGeometry {
    PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, if counterclockwise { 1.0 } else { -1.0 }),
            CYLINDER_RADIUS,
        )
        .expect("a circle"),
    )
}

/// The same counterclockwise circle as four rational quadratic quarter
/// arcs, three of them crowded into the first hundredth of `[0, 1]`.
fn crowded_nurbs_circle() -> PcurveGeometry {
    let r = CYLINDER_RADIUS;
    let points = vec![
        Point2::new(r, 0.0),
        Point2::new(r, r),
        Point2::new(0.0, r),
        Point2::new(-r, r),
        Point2::new(-r, 0.0),
        Point2::new(-r, -r),
        Point2::new(0.0, -r),
        Point2::new(r, -r),
        Point2::new(r, 0.0),
    ];
    let corner = std::f64::consts::FRAC_1_SQRT_2;
    let weights = vec![1.0, corner, 1.0, corner, 1.0, corner, 1.0, corner, 1.0];
    let knots = vec![
        0.0, 0.0, 0.0, 0.01, 0.01, 0.02, 0.02, 0.03, 0.03, 1.0, 1.0, 1.0,
    ];
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(2, knots, points, Some(weights), false)
            .expect("a rational quadratic circle"),
    }
}

/// The fraction of a range that the steps comparing a use with its coedge
/// take from their starts.
const DIRECTION_STEP: f64 = 1.0e-3;

/// Whether the one parameter curve use of each coedge on a plane in `ir`
/// runs in the coedge's traversal: its point a thousandth along its
/// interval, on the plane, lies nearer the coedge's point a thousandth along
/// its traversal than the one a thousandth before the traversal's end.
fn plane_uses_run_with_their_coedges(ir: &CadIr) -> bool {
    use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
    use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::topology::Sense;
    let geometry = &ir.geometry;
    geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.pcurves.len() == 1)
        .filter_map(|coedge| {
            let face = geometry
                .loops
                .iter()
                .find(|loop_| loop_.id == coedge.owner_loop)?
                .face
                .clone();
            let surface = geometry
                .faces
                .iter()
                .find(|candidate| candidate.id == face)?
                .surface
                .clone();
            let surface = &geometry
                .surfaces
                .iter()
                .find(|candidate| candidate.id == surface)?
                .geometry;
            if !matches!(
                surface,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            ) {
                return None;
            }
            Some((coedge, surface))
        })
        .all(|(coedge, surface)| {
            let edge = geometry
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .expect("an edge");
            let curve = edge.carrier.curve().expect("a curve");
            let curve = geometry
                .curves
                .iter()
                .find(|candidate| candidate.id == *curve)
                .expect("a curve record");
            let [start, end] = edge
                .carrier
                .param_range()
                .or(curve.parameter_range.map(Into::into))
                .map_or([0.0, TAU], |range| {
                    range
                        .finite_components()
                        .map(cadmpeg_ir::scalar::FiniteReal::get)
                });
            let step = (end - start) * DIRECTION_STEP;
            let (first, sign) = match coedge.sense {
                Sense::Forward => (start, 1.0),
                Sense::Reversed => (end, -1.0),
            };
            let edge_point = |parameter: f64| {
                curve_point(Standard, &curve.geometry, parameter)
                    .expect("an edge point")
                    .get()
            };
            let ahead = edge_point(first + sign * step);
            let behind = edge_point(first - sign * step);
            let pcurve_use = &coedge.pcurves[0];
            let pcurve = geometry
                .pcurves
                .iter()
                .find(|candidate| candidate.id == pcurve_use.pcurve)
                .expect("a pcurve");
            let [from, to] = pcurve_use.parameter_range.map_or_else(
                || {
                    pcurve
                        .parameter_range()
                        .expect("a pcurve range")
                        .finite_components()
                        .map(cadmpeg_ir::scalar::FiniteReal::get)
                },
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints,
            );
            let uv = pcurve_uv(
                Standard,
                &pcurve.geometry,
                from + (to - from) * DIRECTION_STEP,
            )
            .expect("a pcurve point")
            .get();
            let point = surface_point(Standard, surface, uv.u, uv.v)
                .expect("a plane point")
                .get();
            point.distance(ahead) < point.distance(behind)
        })
}

/// Writes `ir` to IGES 5.3 and reads it back: every face is written, each
/// cap boundary runs its parameter curve with its edge use, and the
/// cylinder keeps its measured volume, area and centroid.
fn assert_round_trip(ir: &CadIr) {
    let plan = plan_at(IgesVersion::V5_3, ir, None).expect("plan the cylinder");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the cylinder");
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::WriterFaceOmitted.kind()),
        "{:?}",
        report.losses
    );
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written cylinder");
    assert_eq!(decoded.ir().geometry.faces.len(), 3);
    assert!(
        !decoded.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::BoundaryPcurveDisagrees.kind()
                || loss.code == IgesLossCode::BoundaryWindingUnresolved.kind()
        }),
        "{:?}",
        decoded.report().losses
    );
    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(plane_uses_run_with_their_coedges(decoded.ir()));
    measures_agree("cylinder", ir, decoded.ir())
        .expect("the round trip keeps its measured geometry");
}

#[test]
fn caps_bounded_by_counterclockwise_circle_pcurves_keep_their_faces() {
    assert_round_trip(&cylinder_with_cap_pcurves(&cap_circle(true), TAU));
}

#[test]
fn caps_bounded_by_clockwise_circle_pcurves_keep_their_faces() {
    assert_round_trip(&cylinder_with_cap_pcurves(&cap_circle(false), TAU));
}

/// A closed pcurve whose parameter is not proportional to its edge's is
/// still run in the direction of its edge use.
#[test]
fn caps_bounded_by_crowded_nurbs_circles_keep_their_faces() {
    assert_round_trip(&cylinder_with_cap_pcurves(&crowded_nurbs_circle(), 1.0));
}

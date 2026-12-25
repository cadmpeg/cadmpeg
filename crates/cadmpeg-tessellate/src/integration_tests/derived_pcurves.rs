// SPDX-License-Identifier: Apache-2.0
//! Pcurves derived to a tolerance: each derived pcurve mapped onto its
//! surface follows the edge curve within that tolerance.

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{model_curve_point_by_id, model_surface_point_by_id};
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::push_vertex;

use super::face_records::{push_face, push_loop, push_side, push_surface};
use crate::{DerivedPcurve, Options, Tessellator};

const SPAN_CHECKS: u32 = 32;

/// The point at `s` of the clamped B-spline of degree
/// [`DerivedPcurve::DEGREE`], by de Boor's algorithm.
fn spline_point(curve: &DerivedPcurve, s: f64) -> [f64; 2] {
    let degree = DerivedPcurve::DEGREE;
    let knots = &curve.knots;
    let last = curve.control_points.len() - 1;
    let span = (degree..=last)
        .rev()
        .find(|&span| knots[span] <= s && knots[span] < knots[span + 1])
        .unwrap_or(degree);
    let mut points: Vec<[f64; 2]> = (0..=degree)
        .map(|j| curve.control_points[span - degree + j])
        .collect();
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let at = span - degree + j;
            let alpha = (s - knots[at]) / (knots[at + 1 + degree - r] - knots[at]);
            let previous = points[j - 1];
            for (value, before) in points[j].iter_mut().zip(previous) {
                *value = (1.0 - alpha) * before + alpha * *value;
            }
        }
    }
    points[degree]
}

struct Derived {
    /// The largest distance between a derived pcurve mapped onto the
    /// surface and its edge curve.
    gap: f64,
    /// The largest control point count of one derived pcurve.
    most: usize,
    /// The number of derived pcurves.
    count: usize,
}

fn derived_gap(ir: &CadIr, face: &FaceId, tolerance: f64) -> Derived {
    let options = Options {
        pcurve_tolerance: Some(tolerance),
        ..Options::default()
    };
    let mesh = Tessellator::new(ir, options).face(face).unwrap();
    let index = ModelIndex::new_model_only(ir);
    let admission = EvaluationAdmission::Standard;
    let surface = &index.faces(face.as_str(), StandardIndex).unwrap().surface;
    let mut found = Derived {
        gap: 0.0,
        most: 0,
        count: 0,
    };
    for trace in &mesh.coedges {
        let coedge = index.coedges(trace.coedge.as_str(), StandardIndex).unwrap();
        let edge = index.edges(coedge.edge.as_str(), StandardIndex).unwrap();
        let (Some(curve), Some(derived)) = (edge.curve(), trace.derived.as_ref()) else {
            continue;
        };
        found.count += 1;
        assert_eq!(
            derived.knots.len(),
            derived.control_points.len() + DerivedPcurve::DEGREE + 1
        );
        assert!(derived.knots.windows(2).all(|pair| pair[0] <= pair[1]));
        found.most = found.most.max(derived.control_points.len());
        let [start, end] = edge.param_range().unwrap().get();
        let [start, end] = if coedge.sense == Sense::Forward {
            [start, end]
        } else {
            [end, start]
        };
        for pair in derived.knots.windows(2).filter(|pair| pair[0] < pair[1]) {
            for step in 0..=SPAN_CHECKS {
                let s = pair[0] + (pair[1] - pair[0]) * f64::from(step) / f64::from(SPAN_CHECKS);
                let [u, v] = spline_point(derived, s);
                let on_surface = model_surface_point_by_id(admission, &index, surface, u, v)
                    .unwrap()
                    .get();
                let on_curve =
                    model_curve_point_by_id(admission, &index, curve, start + (end - start) * s)
                        .unwrap()
                        .get();
                found.gap = found.gap.max(on_surface.distance(on_curve));
            }
        }
    }
    found
}

const CAP_RADIUS: f64 = 3.0;
const CAP_TILT: f64 = std::f64::consts::FRAC_PI_4;
const CAP_HALF_ANGLE: f64 = 0.5;
const POLE_CLEARANCE: f64 = 0.05;

fn tilted_sphere_cap(tilt: f64) -> (CadIr, FaceId) {
    let r = CAP_RADIUS;
    let axis = Vector3::new(tilt.sin(), 0.0, tilt.cos());
    let across = Vector3::new(0.0, 1.0, 0.0);
    let center = Point3::new(0.0, 0.0, 0.0).translated(axis, r * CAP_HALF_ANGLE.cos());
    let rim = r * CAP_HALF_ANGLE.sin();
    let mut ir = CadIr::empty();
    let sphere = SphereSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        r,
    )
    .unwrap();
    push_surface(&mut ir, "sphere", SolvedSurfaceGeometry::Sphere(sphere));
    push_vertex(&mut ir, "rim", center.translated(across, rim));
    let coedge = push_side(
        &mut ir,
        "rim",
        "cap",
        SolvedCurveGeometry::Circle(CircleCurve::try_new(center, axis, across, rim).unwrap()),
        [0.0, std::f64::consts::TAU],
        ["rim", "rim"],
        Sense::Forward,
    );
    let loop_id = push_loop(&mut ir, "cap", "cap", vec![coedge]);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "cap", "sphere", Sense::Forward, loops);
    (ir, face)
}

fn skewed_quad_on_graded_patch() -> (CadIr, FaceId) {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let corner = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let (mut ir, face) = super::quad_on_patch(
        [
            corner(0.3, 0.2),
            corner(1.7, 0.6),
            corner(1.5, 1.8),
            corner(0.4, 1.3),
        ],
        Sense::Forward,
        true,
    );
    let pole = |x: f64, y: f64| Point3::new(x, y, 0.0);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::from_lanes(
                vec![
                    vec![pole(0.0, 0.0), pole(0.0, 2.0)],
                    vec![pole(0.4, 0.0), pole(0.4, 2.0)],
                    vec![pole(2.0, 0.0), pole(2.0, 2.0)],
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap(),
    ));
    (ir, face)
}

#[test]
fn derived_pcurves_follow_their_edges_within_the_pcurve_tolerance() {
    let near_pole = std::f64::consts::FRAC_PI_2 - CAP_HALF_ANGLE - POLE_CLEARANCE;
    for (name, (ir, face), tolerance, derives) in [
        ("cap", tilted_sphere_cap(CAP_TILT), 1e-7, true),
        ("near pole", tilted_sphere_cap(near_pole), 1e-7, true),
        ("lune", super::lune::sphere_less_a_lune(), 1e-7, false),
        ("patch", skewed_quad_on_graded_patch(), 1e-9, true),
    ] {
        let found = derived_gap(&ir, &face, tolerance);
        assert_eq!(found.count > 0, derives, "{name}");
        assert!(
            found.gap <= tolerance,
            "{name}: gap {} past {tolerance}",
            found.gap
        );
    }
}

#[test]
fn a_derived_rim_takes_far_fewer_control_points_than_a_polyline() {
    let tolerance = 1e-7;
    let (ir, face) = tilted_sphere_cap(CAP_TILT);
    let found = derived_gap(&ir, &face, tolerance);
    let r = CAP_RADIUS * CAP_HALF_ANGLE.sin();
    let cubic_spans = std::f64::consts::TAU / (384.0 * tolerance / r).powf(0.25);
    let straight_spans = std::f64::consts::TAU / (8.0 * tolerance / r).sqrt();
    let most = cadmpeg_core::convert::f64_from_index(found.most).unwrap();
    assert!(most <= 3.0 * 4.0 * cubic_spans, "{most} control points");
    assert!(most * 10.0 < straight_spans, "{most} control points");
}

#[test]
fn chords_within_the_tolerance_derive_no_pcurve() {
    let (ir, face) = super::square_on_patch(Sense::Forward);
    assert_eq!(derived_gap(&ir, &face, 1e-9).count, 0);
}

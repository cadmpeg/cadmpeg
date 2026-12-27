// SPDX-License-Identifier: Apache-2.0
//! The rational B-spline forms equal their analytic sources at sample
//! parameters, through the parameter maps the forms state.

use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{
    nurbs_curve_point_at, nurbs_surface_point, pcurve_uv, surface_point_solved,
};
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface, SphereSurface, TorusSurface};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, PlacedPcurve, TrimmedPcurve,
};
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::transform::Transform2;

use super::{
    analytic_patch, composed_pcurve, conic_arcs, pcurve_geometry, pcurve_spline, HomogeneousSpline,
    ParameterMap, PatchChart, RationalArc,
};

const EXACT_FORM_AGREEMENT: f64 = 1e-9;

fn samples(range: [f64; 2]) -> impl Iterator<Item = f64> {
    (0..=8).map(move |step| range[0] + (range[1] - range[0]) * f64::from(step) / 8.0)
}

fn axis() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn reference() -> Vector3 {
    Vector3::new(1.0, 0.0, 0.0)
}

pub(super) fn stated(arcs: RationalArc, hyperbolic: bool, value: f64) -> f64 {
    let [start, end] = arcs.span_at(value);
    let half = (end - start) / 2.0;
    let ratio = (value - start) / half - 1.0;
    let offset = if hyperbolic {
        2.0 * (ratio * (half / 2.0).tanh()).atanh()
    } else {
        2.0 * (ratio * (half / 2.0).tan()).atan()
    };
    start + half + offset
}

#[test]
fn arc_axis_parameter_map_inverts_and_reaches_the_conic_point() {
    for (range, hyperbolic) in [
        ([0.3, 5.9], false),
        ([-1.0, 0.5], false),
        ([0.0, TAU], false),
        ([-1.5, 2.0], true),
    ] {
        let arcs = conic_arcs(range, hyperbolic).expect("the range has arcs");
        let curve = arcs
            .curve(
                Point3::new(0.0, 0.0, 0.0),
                reference(),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .expect("the conic has a rational form");
        for angle in samples(range) {
            let parameter = arcs.parameter(angle);
            assert!(
                (stated(arcs, hyperbolic, parameter) - angle).abs()
                    <= EXACT_FORM_AGREEMENT * (1.0 + angle.abs()),
                "{range:?} {angle}"
            );
            let point = nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, parameter)
                .expect("the arc has a point");
            let expected = if hyperbolic {
                Point3::new(angle.cosh(), angle.sinh(), 0.0)
            } else {
                Point3::new(angle.cos(), angle.sin(), 0.0)
            };
            assert!(
                point.distance(expected) <= EXACT_FORM_AGREEMENT * (1.0 + angle.abs().exp()),
                "{range:?} {angle}"
            );
        }
    }
}

fn assert_patch_equals(surface: &SolvedSurfaceGeometry, u: [f64; 2], v: [f64; 2]) {
    let form = RevolvedForm::of(surface).expect("a carrier of revolution");
    let patch = analytic_patch(&form, u, v).expect("the carrier has a NURBS patch");
    for a in samples(u) {
        for b in samples(v) {
            let expected = surface_point_solved(EvaluationAdmission::Standard, surface, a, b)
                .expect("the carrier has a point")
                .get();
            let actual = nurbs_surface_point(
                EvaluationAdmission::Standard,
                &patch.surface,
                patch.chart.u.apply(a),
                patch.chart.v.apply(b),
            )
            .expect("the patch has a point");
            let scale = 1.0 + expected.x.abs().max(expected.y.abs()).max(expected.z.abs());
            assert!(
                actual.distance(expected) <= EXACT_FORM_AGREEMENT * scale,
                "{surface:?} at ({a}, {b})"
            );
        }
    }
}

#[test]
fn analytic_patches_equal_their_carriers() {
    let origin = Point3::new(1.0, -2.0, 0.5);
    let tilted = Vector3::new(0.0, 0.6, 0.8);
    let cylinder =
        CylinderSurface::try_new(origin, tilted, reference(), 2.0).expect("cylinder fixture");
    assert_patch_equals(
        &SolvedSurfaceGeometry::Cylinder(cylinder),
        [0.3, 5.9],
        [-1.0, 3.0],
    );
    for ratio in [1.0, 0.6] {
        let cone = ConeSurface::try_new(origin, axis(), reference(), 1.5, ratio, 0.3)
            .expect("cone fixture");
        assert_patch_equals(&SolvedSurfaceGeometry::Cone(cone), [0.0, TAU], [-0.5, 2.0]);
    }
    let sphere = SphereSurface::try_new(origin, axis(), reference(), 3.0).expect("sphere fixture");
    assert_patch_equals(
        &SolvedSurfaceGeometry::Sphere(sphere),
        [-1.0, 4.0],
        [-1.2, 1.4],
    );
    let torus =
        TorusSurface::try_new(origin, axis(), reference(), 4.0, 1.0).expect("torus fixture");
    assert_patch_equals(&SolvedSurfaceGeometry::Torus(torus), [0.0, TAU], [0.0, TAU]);
}

#[test]
fn a_torus_with_a_reversed_parameter_frame_has_the_patch_of_its_stated_parameters() {
    let origin = Point3::new(1.0, -2.0, 0.5);
    for minor in [1.0, -1.0] {
        let standard =
            TorusSurface::try_new(origin, axis(), reference(), 4.0, minor).expect("torus fixture");
        let reversed = TorusSurface::with_parameter_frame_reversed(
            standard.center(),
            *standard.frame(),
            standard.major_radius(),
            standard.minor_radius(),
            true,
        );
        assert_patch_equals(
            &SolvedSurfaceGeometry::Torus(reversed),
            [-0.5, 2.5],
            [0.2, 4.0],
        );
    }
}

fn uv(u: f64, v: f64) -> Point3 {
    Point3::new(u, v, 0.0)
}

fn composed(
    spline: HomogeneousSpline,
    chart: &PatchChart,
    tolerance: f64,
) -> Result<PcurveGeometry, String> {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Geometry);
    composed_pcurve(&ctx, spline, chart, tolerance).expect("the fit is within the limits")
}

/// A line that moves along both parameters of a cylinder or a torus, and a
/// curve that turns back along the angle, have an image that is no spline.
#[test]
fn a_composition_without_an_exact_form_follows_the_stated_curve() {
    let around = ParameterMap::Arc(conic_arcs([0.0, 3.0], false).expect("angular range"));
    let diagonal = HomogeneousSpline::line(uv(0.5, 0.0), uv(2.5, 1.0), [0.0, 1.0]);
    let back = PcurveNurbs::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                Point2::new(0.2, 1.0),
                Point2::new(2.8, 1.0),
                Point2::new(0.4, 1.0),
            ],
        },
        false,
    )
    .expect("a parabola");
    for (source, v) in [
        (diagonal.clone(), ParameterMap::Identity),
        (diagonal, around),
        (HomogeneousSpline::from(&back), ParameterMap::Identity),
    ] {
        let stated = pcurve_geometry(source.clone()).expect("the stated curve");
        let chart = PatchChart {
            u: around,
            v,
            speeds: [1.0; 2],
        };
        let written = composed(source, &chart, 1.0).expect("the image has a fit");
        for parameter in samples([0.0, 1.0]) {
            let [stated, written] = [&stated, &written].map(|curve| {
                pcurve_uv(EvaluationAdmission::Standard, curve, parameter).expect("a point")
            });
            assert!((written.u - around.apply(stated.u)).abs() <= 1.0e-6);
            assert!((written.v - v.apply(stated.v)).abs() <= 1.0e-6);
        }
    }
}

/// The trim of a large face keeps the distance from its edge that the face
/// allows, and does not pass the boundary of the patch that it touches at its
/// end.
#[test]
fn the_fit_of_a_trim_keeps_the_tolerance_of_a_large_face_inside_the_patch() {
    const TOLERANCE: f64 = 1.0e-7;
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis(), reference(), 500.0)
            .expect("cylinder fixture"),
    );
    let form = RevolvedForm::of(&cylinder).expect("a carrier of revolution");
    let patch = analytic_patch(&form, [0.2, 1.5], [-11.1, -11.0]).expect("a patch");
    let touching = PcurveNurbs::new(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                Point2::new(0.2, -11.0),
                Point2::new(0.6, -11.07),
                Point2::new(1.1, -11.1),
                Point2::new(1.5, -11.1),
            ],
        },
        false,
    )
    .expect("a cubic");
    let source = PcurveGeometry::Nurbs {
        nurbs: touching.clone(),
    };
    let written = composed(HomogeneousSpline::from(&touching), &patch.chart, TOLERANCE)
        .expect("the image has a fit");
    for step in 0..=1000_u32 {
        let parameter = f64::from(step) / 1000.0;
        let [stated, image] = [&source, &written].map(|curve| {
            pcurve_uv(EvaluationAdmission::Standard, curve, parameter).expect("a point")
        });
        let expected =
            surface_point_solved(EvaluationAdmission::Standard, &cylinder, stated.u, stated.v)
                .expect("the carrier has a point")
                .get();
        let actual = nurbs_surface_point(
            EvaluationAdmission::Standard,
            &patch.surface,
            image.u,
            image.v,
        )
        .expect("the patch has a point");
        assert!(actual.distance(expected) <= TOLERANCE, "{parameter}");
    }
    let PcurveGeometry::Nurbs { nurbs } = written else {
        panic!("the image is a spline");
    };
    for pole in nurbs.pole_rows().raw_points() {
        assert!((-11.1..=-11.0).contains(&pole.v), "{pole:?}");
    }
}

#[test]
fn a_placed_and_trimmed_circle_has_a_spline_in_both_directions() {
    let circle = PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(1.0, 2.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            0.5,
        )
        .expect("a circle"),
    );
    let trimmed = PcurveGeometry::Trimmed(
        TrimmedPcurve::try_new([0.0, 3.0], true, Box::new(circle)).expect("a trimmed circle"),
    );
    let placed = PcurveGeometry::Transformed(
        PlacedPcurve::try_new(
            Box::new(trimmed),
            Transform2::affine([[0.0, -2.0, 0.0], [2.0, 0.0, 1.0]]).expect("a finite map"),
        )
        .expect("a placed circle"),
    );
    let ends = [0.5, 2.5].map(|angle| {
        pcurve_uv(EvaluationAdmission::Standard, &placed, angle).expect("the pcurve has a point")
    });
    for (range, [first, last]) in [([0.5, 2.5], ends), ([2.5, 0.5], [ends[1], ends[0]])] {
        let spline = pcurve_spline(&placed, range).expect("a placed circle has a spline");
        let points: Vec<Point3> = spline.points().collect();
        for (point, end) in [(points[0], first), (points[points.len() - 1], last)] {
            assert!(point.distance(uv(end.u, end.v)) <= EXACT_FORM_AGREEMENT);
        }
    }
    let error = pcurve_spline(&placed, [0.0, TAU + 0.5]).expect_err("more than one revolution");
    assert!(error.contains("exceeds one revolution"), "{error}");
}

#[test]
fn pieces_meet_by_the_distance_of_their_ends() {
    let from =
        |start: Point3| HomogeneousSpline::line(start, Point3::new(1.0, 1.0, 1.0), [1.0, 2.0]);
    let first = HomogeneousSpline::line(Point3::new(-1.0, 0.0, 0.0), uv(0.0, 0.0), [0.0, 1.0]);
    for (step, meets) in [(0.5e-9, true), (0.8e-9, false)] {
        let start = Point3::new(step, step, step);
        assert_eq!(
            super::joined(first.clone(), from(start)).is_ok(),
            meets,
            "{step} along each axis"
        );
    }
}

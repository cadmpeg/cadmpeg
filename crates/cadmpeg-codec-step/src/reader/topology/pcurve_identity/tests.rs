// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
};
use cadmpeg_ir::geometry::pcurve::{CirclePcurve, LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::is_curve;

const BOUND: f64 = 1.0e-6;

fn x() -> Vector3 {
    Vector3::new(1.0, 0.0, 0.0)
}

fn z() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn at(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn cylinder() -> SurfaceGeometry {
    let surface = CylinderSurface::try_new(at(0.0, 0.0, 0.0), z(), x(), 5.0).unwrap();
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(surface))
}

fn plane() -> SurfaceGeometry {
    let surface = PlaneSurface::try_new(at(0.0, 0.0, 2.0), z(), x()).unwrap();
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(surface))
}

fn cone(ratio: f64) -> SurfaceGeometry {
    let angle = std::f64::consts::FRAC_PI_4;
    let surface = ConeSurface::try_new(at(0.0, 0.0, 0.0), z(), x(), 5.0, ratio, angle).unwrap();
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(surface))
}

fn pcurve(origin: [f64; 2], direction: [f64; 2]) -> PcurveGeometry {
    PcurveGeometry::Line(LinePcurve::try_new(origin.into(), direction.into()).unwrap())
}

fn circle(center: Point3, axis: Vector3, radius: f64) -> CurveGeometry {
    let curve = CircleCurve::try_new(center, axis, x(), radius).unwrap();
    CurveGeometry::Solved(SolvedCurveGeometry::Circle(curve))
}

fn line(origin: Point3, direction: Vector3) -> CurveGeometry {
    let direction = direction.scale(1.0 / direction.norm());
    let curve = LineCurve::try_new(origin, direction).unwrap();
    CurveGeometry::Solved(SolvedCurveGeometry::Line(curve))
}

#[test]
fn a_line_of_constant_height_is_the_circle_of_its_sense() {
    let surface = cylinder();
    let forward = pcurve([0.0, 3.0], [1.0, 0.0]);
    let backward = pcurve([0.0, 3.0], [-1.0, 0.0]);
    let up = circle(at(0.0, 0.0, 3.0), z(), 5.0);
    let down = circle(at(0.0, 0.0, 3.0), z().scale(-1.0), 5.0);
    assert!(is_curve(&surface, &forward, &up, BOUND));
    assert!(is_curve(&surface, &backward, &down, BOUND));
    assert!(!is_curve(&surface, &backward, &up, BOUND));
    assert!(!is_curve(&surface, &forward, &down, BOUND));
}

#[test]
fn a_circle_apart_from_the_image_by_more_than_the_bound_is_not_it() {
    let surface = cylinder();
    let image = pcurve([0.0, 3.0], [1.0, 0.0]);
    let tilted = Vector3::new(0.0, 1.0e-6, 1.0);
    let tilted = tilted.scale(1.0 / tilted.norm());
    for other in [
        circle(at(0.0, 0.0, 3.000_01), z(), 5.0),
        circle(at(0.0, 0.0, 3.0), z(), 5.000_01),
        circle(at(0.0, 0.0, 3.0), tilted, 5.0),
    ] {
        assert!(!is_curve(&surface, &image, &other, BOUND));
        assert!(is_curve(&surface, &image, &other, 1.0e-4));
    }
}

#[test]
fn a_line_of_constant_angle_is_the_ruling_of_its_sense() {
    let up = pcurve([0.0, 0.0], [0.0, 2.0]);
    let ruling = line(at(5.0, 0.0, 0.0), z());
    let reversed = line(at(5.0, 0.0, 0.0), z().scale(-1.0));
    assert!(is_curve(&cylinder(), &up, &ruling, BOUND));
    assert!(!is_curve(&cylinder(), &up, &reversed, BOUND));
    let slanted = line(at(5.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 1.0));
    assert!(is_curve(&cone(1.0), &up, &slanted, BOUND));
}

#[test]
fn an_image_that_is_no_line_or_circle_is_not_compared() {
    let helix = pcurve([0.0, 0.0], [1.0, 1.0]);
    let bottom = circle(at(0.0, 0.0, 0.0), z(), 5.0);
    assert!(!is_curve(&cylinder(), &helix, &bottom, 1.0));
    let section = pcurve([0.0, 0.0], [1.0, 0.0]);
    assert!(is_curve(&cone(1.0), &section, &bottom, BOUND));
    assert!(!is_curve(&cone(0.5), &section, &bottom, 10.0));
    let ellipse = EllipseCurve::try_new(at(0.0, 0.0, 0.0), z(), x(), 5.0, 2.5).unwrap();
    let ellipse = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse));
    assert!(!is_curve(&cone(0.5), &section, &ellipse, BOUND));
}

#[test]
fn a_plane_carries_lines_and_circles_to_its_own_frame() {
    let diagonal = pcurve([1.0, 1.0], [3.0, 4.0]);
    let along = line(at(1.0, 1.0, 2.0), Vector3::new(3.0, 4.0, 0.0));
    let against = line(at(1.0, 1.0, 2.0), Vector3::new(-3.0, -4.0, 0.0));
    assert!(is_curve(&plane(), &diagonal, &along, BOUND));
    assert!(!is_curve(&plane(), &diagonal, &against, BOUND));

    let turning = |y: f64| {
        let [center, x_axis, y_axis] = [[1.0, 1.0], [1.0, 0.0], [0.0, y]].map(Point2::from);
        PcurveGeometry::Circle(CirclePcurve::try_new(center, x_axis, y_axis, 3.0).unwrap())
    };
    let counterclockwise = circle(at(1.0, 1.0, 2.0), z(), 3.0);
    assert!(is_curve(&plane(), &turning(1.0), &counterclockwise, BOUND));
    assert!(!is_curve(
        &plane(),
        &turning(-1.0),
        &counterclockwise,
        BOUND
    ));
    assert!(!is_curve(&plane(), &turning(2.0), &counterclockwise, BOUND));
}

#[test]
fn planar_nurbs_pcurves_prove_lines_circles_and_lifted_splines() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    let knots = || vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

    // Planar NURBS line: proved forward, refused reversed, refused bent.
    let line_nurbs = PcurveNurbs::from_lanes(
        2,
        knots(),
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 1.0),
            Point2::new(2.0, 2.0),
        ],
        None,
        false,
    )
    .unwrap();
    let diag = line(at(0.0, 0.0, 2.0), Vector3::new(1.0, 1.0, 0.0));
    let rev = line(at(0.0, 0.0, 2.0), Vector3::new(-1.0, -1.0, 0.0));
    assert!(is_curve(
        &plane(),
        &PcurveGeometry::Nurbs {
            nurbs: line_nurbs.clone()
        },
        &diag,
        BOUND
    ));
    assert!(!is_curve(
        &plane(),
        &PcurveGeometry::Nurbs { nurbs: line_nurbs },
        &rev,
        BOUND
    ));
    let bent_nurbs = PcurveNurbs::from_lanes(
        2,
        knots(),
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 1.1),
            Point2::new(2.0, 2.0),
        ],
        None,
        false,
    )
    .unwrap();
    assert!(!is_curve(
        &plane(),
        &PcurveGeometry::Nurbs {
            nurbs: bent_nurbs.clone()
        },
        &diag,
        BOUND
    ));

    // Planar rational quadratic quarter-circle on plane z=2, radius 3.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ccw_arc = PcurveNurbs::from_lanes(
        2,
        knots(),
        vec![
            Point2::new(3.0, 0.0),
            Point2::new(3.0, 3.0),
            Point2::new(0.0, 3.0),
        ],
        Some(vec![1.0, w, 1.0]),
        false,
    )
    .unwrap();
    let cw_arc = PcurveNurbs::from_lanes(
        2,
        knots(),
        vec![
            Point2::new(0.0, 3.0),
            Point2::new(3.0, 3.0),
            Point2::new(3.0, 0.0),
        ],
        Some(vec![1.0, w, 1.0]),
        false,
    )
    .unwrap();
    let ccw_circle = circle(at(0.0, 0.0, 2.0), z(), 3.0);
    let wrong_radius = circle(at(0.0, 0.0, 2.0), z(), 3.01);
    assert!(is_curve(
        &plane(),
        &PcurveGeometry::Nurbs {
            nurbs: ccw_arc.clone()
        },
        &ccw_circle,
        BOUND
    ));
    assert!(!is_curve(
        &plane(),
        &PcurveGeometry::Nurbs { nurbs: cw_arc },
        &ccw_circle,
        BOUND
    ));
    assert!(!is_curve(
        &plane(),
        &PcurveGeometry::Nurbs { nurbs: ccw_arc },
        &wrong_radius,
        BOUND
    ));

    // Planar NURBS lifted to identical 3D NURBS.
    let lifted: NurbsCurve = bent_nurbs.lift(|p| Point3::new(p.u, p.v, 2.0)).unwrap();
    let shifted: NurbsCurve = bent_nurbs.lift(|p| Point3::new(p.u, p.v, 2.5)).unwrap();
    assert!(is_curve(
        &plane(),
        &PcurveGeometry::Nurbs {
            nurbs: bent_nurbs.clone()
        },
        &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted)),
        BOUND
    ));
    assert!(!is_curve(
        &plane(),
        &PcurveGeometry::Nurbs { nurbs: bent_nurbs },
        &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(shifted)),
        BOUND
    ));
}

#[test]
fn constant_parameter_nurbs_pcurve_proves_analytic_isoline() {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    let ruling_nurbs = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 1.0),
            Point2::new(0.0, 2.0),
        ],
        None,
        false,
    )
    .unwrap();
    let ruling = line(at(5.0, 0.0, 0.0), z());
    let reversed = line(at(5.0, 0.0, 0.0), z().scale(-1.0));
    assert!(is_curve(
        &cylinder(),
        &PcurveGeometry::Nurbs {
            nurbs: ruling_nurbs.clone()
        },
        &ruling,
        BOUND
    ));
    assert!(!is_curve(
        &cylinder(),
        &PcurveGeometry::Nurbs {
            nurbs: ruling_nurbs
        },
        &reversed,
        BOUND
    ));
}

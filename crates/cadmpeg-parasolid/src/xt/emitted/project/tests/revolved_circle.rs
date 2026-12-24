// SPDX-License-Identifier: Apache-2.0
//! Pcurves of circles and generators on a cone and a self-intersecting torus.

use std::f64::consts::PI;

use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, LineCurve, TorusSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Sense};

use crate::xt::emitted::project::{derive_revolved_pcurves, BrepArenas, ProjectedBrep};
use crate::xt::identity::XtScopeRole;

/// One torus with a face on it and one coedge on a coaxial circle.
fn coaxial_circle_fixture(torus: TorusSurface, circle: CircleCurve) -> ProjectedBrep {
    face_curve_fixture(
        SolvedSurfaceGeometry::Torus(torus),
        SolvedCurveGeometry::Circle(circle),
        None,
    )
}

/// One face on `surface` with one coedge on the interval `range` of `curve`.
fn face_curve_fixture(
    surface: SolvedSurfaceGeometry,
    curve: SolvedCurveGeometry,
    range: Option<[f64; 2]>,
) -> ProjectedBrep {
    let surface_id = SurfaceId::mint("test:revolved:surface#1").expect("identity grammar");
    let curve_id = CurveId::mint("test:revolved:curve#1").expect("identity grammar");
    let face_id = FaceId::mint("test:revolved:face#1").expect("identity grammar");
    let shell_id = ShellId::mint("test:revolved:shell#1").expect("identity grammar");
    let loop_id = LoopId::mint("test:revolved:loop#1").expect("identity grammar");
    let coedge_id = CoedgeId::mint("test:revolved:coedge#1").expect("identity grammar");
    let edge_id = EdgeId::mint("test:revolved:edge#1").expect("identity grammar");
    ProjectedBrep {
        surfaces: vec![Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(surface),
            source_object: None,
        }],
        curves: vec![Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(curve),
            source_object: None,
        }],
        faces: vec![Face {
            id: face_id.clone(),
            shell: shell_id,
            surface: surface_id,
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
            name: None,
            color: None,
            tolerance: None,
        }],
        loops: vec![Loop {
            id: loop_id.clone(),
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                    .expect("valid loop ring"),
            ),
        }],
        coedges: vec![Coedge {
            id: coedge_id,
            owner_loop: loop_id,
            edge: edge_id.clone(),
            radial_next: CoedgeId::mint("test:revolved:coedge#2").expect("identity grammar"),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        }],
        edges: vec![Edge {
            id: edge_id,
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), range)
                .expect("valid edge range"),
            ends: None,
            tolerance: None,
        }],
        ..Default::default()
    }
}

fn torus(major: f64, minor: f64) -> TorusSurface {
    TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        major,
        minor,
    )
    .expect("valid torus fixture")
}

fn reversed_torus(major: f64, minor: f64) -> TorusSurface {
    let torus = torus(major, minor);
    TorusSurface::with_parameter_frame_reversed(
        torus.center(),
        *torus.frame(),
        torus.major_radius(),
        torus.minor_radius(),
        true,
    )
}

fn coaxial_circle(height: f64, radius: f64) -> CircleCurve {
    CircleCurve::try_new(
        Point3::new(0.0, 0.0, height),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .expect("valid coaxial circle fixture")
}

fn derived_lines(brep: &ProjectedBrep) -> Vec<(f64, f64, f64, f64)> {
    derive_revolved_pcurves(
        BrepArenas::of(brep),
        &super::DerivedPassPolicy,
        XtScopeRole::Stream(0),
        ["circle:", "generator:"],
    )
    .expect("derivation of the pcurves")
    .derived
    .into_iter()
    .map(|(_, pcurve)| {
        let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) = &pcurve.geometry else {
            panic!("expected an affine line pcurve");
        };
        let origin = line.origin().as_raw();
        let direction = line.direction().as_raw();
        (origin.u, origin.v, direction.u, direction.v)
    })
    .collect()
}

/// The circle point at its own parameter, in millimetres.
fn circle_point(circle: &CircleCurve, t: f64) -> Point3 {
    let center = circle.center().get();
    let axis = circle.frame().axis().as_raw();
    let reference = circle.frame().reference().as_raw();
    let transverse = axis.cross(*reference);
    let radius = circle.radius().get();
    Point3::new(
        center.x + radius * (t.cos() * reference.x + t.sin() * transverse.x),
        center.y + radius * (t.cos() * reference.y + t.sin() * transverse.y),
        center.z + radius * (t.cos() * reference.z + t.sin() * transverse.z),
    )
}

/// The torus point of the table at `(u, v)`, in millimetres.
fn torus_point(major: f64, minor: f64, u: f64, v: f64) -> Point3 {
    let ring = major + minor * v.cos();
    Point3::new(ring * u.cos(), ring * u.sin(), minor * v.sin())
}

fn assert_maps_the_circle(brep: &ProjectedBrep, major: f64, minor: f64, circle: &CircleCurve) {
    let lines = derived_lines(brep);
    assert_eq!(lines.len(), 1);
    let (u, v, du, dv) = lines[0];
    for t in [0.0, 0.4, 1.0, 3.0, 2.0 * PI] {
        let image = torus_point(major, minor, u + t * du, v + t * dv);
        let on_circle = circle_point(circle, t);
        let gap = (image.x - on_circle.x)
            .hypot(image.y - on_circle.y)
            .hypot(image.z - on_circle.z);
        assert!(
            gap <= 1.0e-12,
            "the pcurve leaves the circle at t={t}: {gap}"
        );
    }
}

#[test]
fn an_inner_sheet_circle_takes_the_inner_sheets_latitude() {
    // (rho + R)^2 + z^2 = r^2 at radius 2 and height 3 for R = 2 and r = 5.
    let circle = coaxial_circle(3.0, 2.0);
    let brep = coaxial_circle_fixture(torus(2.0, 5.0), circle);
    let (u, v, _, _) = derived_lines(&brep)[0];
    assert!((u - PI).abs() <= 1.0e-12, "the inner sheet lies at u + pi");
    let expected = 3.0_f64.atan2(-4.0);
    assert!((v - expected).abs() <= 1.0e-12);
    assert_maps_the_circle(&brep, 2.0, 5.0, &circle);
}

#[test]
fn an_outer_sheet_circle_keeps_the_outer_sheets_latitude() {
    // (rho - R)^2 + z^2 = r^2 at radius 6 and height 3 for R = 2 and r = 5.
    let circle = coaxial_circle(3.0, 6.0);
    let brep = coaxial_circle_fixture(torus(2.0, 5.0), circle);
    let (u, v, _, _) = derived_lines(&brep)[0];
    assert!(u.abs() <= 1.0e-12, "the outer sheet keeps the azimuth");
    assert!((v - 3.0_f64.atan2(4.0)).abs() <= 1.0e-12);
    assert_maps_the_circle(&brep, 2.0, 5.0, &circle);
}

#[test]
fn a_circle_on_neither_sheet_withholds_the_derived_pcurve() {
    let brep = coaxial_circle_fixture(torus(2.0, 5.0), coaxial_circle(3.0, 3.0));
    assert!(derived_lines(&brep).is_empty());
}

#[test]
fn a_circle_on_a_ring_torus_keeps_its_own_latitude() {
    // R = 5 and r = 2 hold one sheet only, so the inner-sheet test cannot
    // admit a circle that lies off it.
    let circle = coaxial_circle(1.0, 5.0 + 3.0_f64.sqrt());
    let brep = coaxial_circle_fixture(torus(5.0, 2.0), circle);
    let (u, v, _, _) = derived_lines(&brep)[0];
    assert!(u.abs() <= 1.0e-12);
    assert!((v - 1.0_f64.atan2(3.0_f64.sqrt())).abs() <= 1.0e-12);
    assert_maps_the_circle(&brep, 5.0, 2.0, &circle);
}

#[test]
fn a_reversed_parameter_frame_mirrors_the_latitude_and_moves_the_azimuth() {
    // Both sheets of the self-intersecting torus R = 2 and r = 5 at height 3,
    // and one circle on the ring torus R = 5 and r = 2.
    for (major, minor, height, radius, azimuth, latitude) in [
        (2.0, 5.0, 3.0, 2.0, 0.0, 3.0_f64.atan2(4.0)),
        (2.0, 5.0, 3.0, 6.0, PI, 3.0_f64.atan2(-4.0)),
        (
            5.0,
            2.0,
            1.0,
            5.0 + 3.0_f64.sqrt(),
            PI,
            1.0_f64.atan2(-(3.0_f64.sqrt())),
        ),
    ] {
        let circle = coaxial_circle(height, radius);
        let brep = coaxial_circle_fixture(reversed_torus(major, minor), circle);
        let lines = derived_lines(&brep);
        assert_eq!(lines.len(), 1);
        let (u, v, du, dv) = lines[0];
        assert!((u - azimuth).abs() <= 1.0e-12, "azimuth {u} at {radius}");
        assert!((v - latitude).abs() <= 1.0e-12, "latitude {v} at {radius}");
        for t in [0.0, 0.4, 1.0, 3.0, 2.0 * PI] {
            let image = torus_point(major, minor, u + t * du + PI, PI - (v + t * dv));
            let on_circle = circle_point(&circle, t);
            let gap = (image.x - on_circle.x)
                .hypot(image.y - on_circle.y)
                .hypot(image.z - on_circle.z);
            assert!(gap <= 1.0e-12, "the pcurve leaves the circle: {gap}");
        }
    }
}

/// The cone of radius `1 + v` at the height `v`.
fn unit_cone() -> SolvedSurfaceGeometry {
    ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
        std::f64::consts::FRAC_PI_4,
    )
    .map(SolvedSurfaceGeometry::Cone)
    .expect("valid cone fixture")
}

fn cone_point(u: f64, v: f64) -> Point3 {
    let ring = 1.0 + v;
    Point3::new(ring * u.cos(), ring * u.sin(), v)
}

/// The angle of a point on the far nappe is half a turn from its azimuth, so a
/// generator that starts at the apex has one angle in each direction.
#[test]
fn a_generator_of_a_cone_keeps_one_angle() {
    let slant = std::f64::consts::FRAC_1_SQRT_2;
    let azimuth = 0.7_f64;
    let outward = Vector3::new(slant * azimuth.cos(), slant * azimuth.sin(), slant);
    let apex = Point3::new(0.0, 0.0, -1.0);
    for range in [[0.0, 2.0], [-3.0, -1.0], [-3.0, 2.0]] {
        let line = LineCurve::try_new(apex, outward).expect("valid line fixture");
        let brep = face_curve_fixture(unit_cone(), SolvedCurveGeometry::Line(line), Some(range));
        let lines = derived_lines(&brep);
        let [(u, v, du, dv)] = lines[..] else {
            panic!("one pcurve over {range:?}");
        };
        assert_eq!(du, 0.0);
        assert!((u - azimuth).abs() <= 1.0e-12, "angle {u} over {range:?}");
        for t in range {
            let on_line = apex + outward.scale(t);
            assert!(cone_point(u, v + t * dv).distance(on_line) <= 1.0e-12);
        }
    }
}

#[test]
fn a_line_that_leaves_the_cone_has_no_pcurve() {
    let line = LineCurve::try_new(Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0))
        .expect("valid line fixture");
    let curve = SolvedCurveGeometry::Line(line);
    let brep = face_curve_fixture(unit_cone(), curve, Some([0.0, 1.0]));
    assert!(derived_lines(&brep).is_empty());
}

#[test]
fn a_circle_on_the_far_nappe_of_a_cone_takes_the_opposite_azimuth() {
    // The radius 1 + v at v = -3 is -2, so the angle u states the point at
    // u + pi of the circle.
    let circle = coaxial_circle(-3.0, 2.0);
    let brep = face_curve_fixture(unit_cone(), SolvedCurveGeometry::Circle(circle), None);
    let lines = derived_lines(&brep);
    assert_eq!(lines.len(), 1);
    let (u, v, du, dv) = lines[0];
    for t in [0.0, 0.4, 1.0, 3.0, 2.0 * PI] {
        let gap = cone_point(u + t * du, v + t * dv).distance(circle_point(&circle, t));
        assert!(
            gap <= 1.0e-12,
            "the pcurve leaves the circle at t={t}: {gap}"
        );
    }
}

#[test]
fn a_circle_through_the_tube_of_a_torus_has_no_revolved_pcurve() {
    let tube = CircleCurve::try_new(
        Point3::new(5.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .expect("valid tube circle fixture");
    let brep = coaxial_circle_fixture(torus(5.0, 2.0), tube);
    assert!(derived_lines(&brep).is_empty());
}

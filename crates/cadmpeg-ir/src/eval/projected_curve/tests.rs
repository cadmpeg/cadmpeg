// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::geometry::analytic::{ConeSurface, CylinderSurface, PlaneSurface, SphereSurface};

fn close(actual: Option<FinitePoint3>, expected: Point3) {
    assert!(actual.unwrap().get().distance(expected) < 1.0e-12);
}

#[test]
fn analytic_normal_projections() {
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let plane =
        SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, axis, reference).unwrap());
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, reference, 2.0).unwrap(),
    );
    let sphere = SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(origin, axis, reference, 2.0).unwrap(),
    );
    let cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            origin,
            axis,
            reference,
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap(),
    );
    for t in [0.0_f64, 0.25, 1.0, 2.0] {
        let point = Point3::new(3.0 * t.cos(), 3.0 * t.sin(), 1.0);
        close(project(&plane, point), Point3::new(point.x, point.y, 0.0));
        close(
            project(&cylinder, point),
            Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 1.0),
        );
        let scale = 2.0 / 10.0_f64.sqrt();
        close(
            project(&sphere, point),
            Point3::new(point.x * scale, point.y * scale, scale),
        );
        close(
            project(&cone, point),
            Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 2.0),
        );
    }
    assert!(project(&sphere, origin).is_none());
    assert!(project(&cylinder, origin).is_none());
}

#[test]
fn planar_line_and_circle_offsets() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    for t in [0.0_f64, 0.25, 1.0, 2.0] {
        close(
            offset(
                Point3::new(t, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                normal,
                2.0,
            ),
            Point3::new(t, 2.0, 0.0),
        );
        close(
            offset(
                Point3::new(3.0 * t.cos(), 3.0 * t.sin(), 0.0),
                Vector3::new(-t.sin(), t.cos(), 0.0),
                normal,
                1.0,
            ),
            Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 0.0),
        );
    }
    assert!(offset(Point3::new(0.0, 0.0, 0.0), normal, normal, 1.0).is_none());
}

#[test]
fn a_circle_offsets_to_a_circle_only_about_its_own_axis() {
    let source = crate::ids::CurveId::mint("test:offset:curve#circle").unwrap();
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        )
        .unwrap(),
    );
    let radius = |normal: Vector3| {
        let offset = PlaneOffset {
            source: &source,
            normal,
            distance: 1.0,
        };
        match offset.solve(&circle)? {
            SolvedCurveGeometry::Circle(circle) => Some(circle.radius().get()),
            _ => None,
        }
    };
    assert_eq!(radius(Vector3::new(0.0, 0.0, 1.0)), Some(2.0));
    assert_eq!(radius(Vector3::new(0.0, 0.0, -1.0)), Some(4.0));
    assert_eq!(radius(Vector3::new(0.6, 0.0, 0.8)), None);
}

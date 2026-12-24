// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared carrier evaluation admission.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::math::Point3;

#[test]
fn a_surface_foot_converges_far_from_the_origin() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    // A cylinder of radius 2 about the z axis through (5000, 5000, 5000);
    // the point 3 mm from the axis along x has its foot 2 mm from it.
    let origin = Point3::new(5000.0, 5000.0, 5000.0);
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            origin,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    ));
    let point = Point3::new(5003.0, 5000.0, 5001.0);
    let (foot, normal) =
        super::analytic_surface_foot(&cylinder, point).expect("the foot converges");
    assert!(foot.distance(Point3::new(5002.0, 5000.0, 5001.0)) < 1e-9);
    assert!((normal.x - 1.0).abs() < 1e-12);
}

#[test]
fn a_surface_foot_converges_with_large_parameters() {
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    const EPS_SAME_POINT_E9: f64 = 1.0e-9;
    // Supports whose origins lie far along their own extent reach a
    // point near the model origin through parameters near 6e5.
    let length = 14.0_f64.sqrt();
    let axis = Vector3::new(1.0 / length, 2.0 / length, 3.0 / length);
    let reference = Vector3::new(2.0 / 5.0_f64.sqrt(), -1.0 / 5.0_f64.sqrt(), 0.0);
    let far = 612_345.678_9;
    let origin = Point3::new(0.4 - far * axis.x, 0.1 - far * axis.y, -0.2 - far * axis.z);
    let point = Point3::new(2.0, 1.0, -1.5);
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, reference, 1.27).unwrap(),
    ));
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(origin, axis.cross(reference), reference).unwrap(),
    ));
    for surface in [&cylinder, &plane] {
        let (foot, normal) =
            super::analytic_surface_foot(surface, point).expect("the foot converges");
        let offset = point.vector_from(foot);
        let along = offset.cross(normal).norm();
        assert!(along < EPS_SAME_POINT_E9, "{along}");
    }
}

#[test]
fn analytic_first_partials_agree_with_the_ir_evaluator() {
    use cadmpeg_ir::geometry::analytic::{
        ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry as S, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    let origin = Point3::new(1.5, -2.25, 0.75);
    let axis = Vector3::new(0.0, 0.6, 0.8);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let surfaces = [
        S::Plane(PlaneSurface::try_new(origin, axis, reference).unwrap()),
        S::Cylinder(CylinderSurface::try_new(origin, axis, reference, 2.5).unwrap()),
        S::Cone(ConeSurface::try_new(origin, axis, reference, 2.5, 0.75, 0.4).unwrap()),
        S::Sphere(SphereSurface::try_new(origin, axis, reference, 2.5).unwrap()),
        S::Torus(TorusSurface::try_new(origin, axis, reference, 7.0, 1.25).unwrap()),
    ];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for surface in surfaces {
        for (u, v) in [(0.0, 0.0), (0.7, -0.3), (2.9, 1.1), (-4.0, 0.45)] {
            let fast = super::analytic_first_partials(&surface, u, v)
                .unwrap()
                .into_raw();
            let exact = cadmpeg_ir::eval::surface_partials(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(&ctx),
                &SurfaceGeometry::Solved(surface.clone()),
                u,
                v,
            )
            .unwrap()
            .into_raw();
            let gap = |left: Vector3, right: Vector3| (left - right).norm();
            assert!(fast.point.distance(exact.point) < 1e-12);
            assert!(gap(fast.du, exact.du) < 1e-12);
            assert!(gap(fast.dv, exact.dv) < 1e-12);
        }
    }
}

#[test]
fn a_surface_foot_converges_on_a_torus_with_a_reversed_parameter_frame() {
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    const EPS_SAME_POINT_E9: f64 = 1.0e-9;
    // A spindle torus about the x axis, major radius 18 and minor radius
    // 53, whose source states its major radius negative. Its tube circle in
    // the half-plane z > 0 has its centre at (0, 0, 18); the point lies on
    // the line from that centre at 49 from it.
    let standard = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        18.0,
        53.0,
    )
    .expect("a torus");
    for reversed in [false, true] {
        let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::with_parameter_frame_reversed(
                standard.center(),
                *standard.frame(),
                standard.major_radius(),
                standard.minor_radius(),
                reversed,
            ),
        ));
        let tube = Point3::new(0.0, 0.0, 18.0);
        let direction = cadmpeg_ir::math::Vector3::new(-0.6, 0.0, 0.8);
        let at = |distance: f64| {
            Point3::new(
                tube.x + direction.x * distance,
                tube.y + direction.y * distance,
                tube.z + direction.z * distance,
            )
        };
        let (foot, normal) =
            super::analytic_surface_foot(&torus, at(49.0)).expect("the foot converges");
        assert!(
            foot.distance(at(53.0)) < EPS_SAME_POINT_E9,
            "{reversed}: {foot:?}"
        );
        assert!(
            normal.cross(direction).norm() < EPS_SAME_POINT_E9,
            "{reversed}: {normal:?}"
        );
    }
}

#[test]
fn the_foot_on_a_sphere_with_a_negative_radius_is_the_nearest_point() {
    use cadmpeg_ir::geometry::analytic::SphereSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    const EPS_SAME_POINT_E12: f64 = 1.0e-12;
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            -13.0,
        )
        .expect("a sphere"),
    ));
    let (foot, _) = super::analytic_surface_foot(&sphere, Point3::new(6.0, 8.0, 24.0))
        .expect("the foot converges");
    assert!(
        foot.distance(Point3::new(3.0, 4.0, 12.0)) < EPS_SAME_POINT_E12,
        "{foot:?}"
    );
}

#[test]
fn analytic_surface_foot_matches_unhoisted_on_all_analytic_surfaces() {
    use cadmpeg_ir::geometry::analytic::{
        ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry as S, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    let reference_foot = |surface: &SurfaceGeometry, point: Point3| {
        let SurfaceGeometry::Solved(solved) = surface else {
            return None;
        };
        let parameters = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?;
        let tolerance = super::FOOT_STEP_TOLERANCE_MM.max(super::rounding_scale(point));
        let [mut u, mut v] = [parameters.get().u, parameters.get().v];
        let mut last = None;
        for _ in 0..super::MAX_FOOT_STEPS {
            let partials = super::analytic_first_partials(solved, u, v)?;
            let (at, du, dv) = (partials.point.get(), partials.du.get(), partials.dv.get());
            let (u_before, v_before) = (u, v);
            let residual = point.vector_from(at);
            let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
            let determinant = uu * vv - uv * uv;
            let normal = du.cross(dv);
            let length = normal.norm();
            if !(determinant > 0.0 && determinant.is_finite() && length > 0.0 && length.is_finite())
            {
                return None;
            }
            let (ru, rv) = (du.dot(residual), dv.dot(residual));
            let step_u = (ru * vv - rv * uv) / determinant;
            let step_v = (rv * uu - ru * uv) / determinant;
            u += step_u;
            v += step_v;
            let moved = (du.x * step_u + dv.x * step_v)
                .hypot(du.y * step_u + dv.y * step_v)
                .hypot(du.z * step_u + dv.z * step_v);
            let foot = (
                at,
                Vector3::new(normal.x / length, normal.y / length, normal.z / length),
            );
            if moved <= tolerance {
                return Some(foot);
            }
            let parameter_rounding = super::ROUNDING_RELATIVE
                * (u_before.abs() * super::max_norm(du)).max(v_before.abs() * super::max_norm(dv));
            last = (moved <= super::rounding_scale(at).max(parameter_rounding)).then_some(foot);
        }
        last
    };
    let origin = Point3::new(1.5, -2.25, 0.75);
    let axis = Vector3::new(0.0, 0.6, 0.8);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let surfaces = [
        SurfaceGeometry::Solved(S::Plane(
            PlaneSurface::try_new(origin, axis, reference).unwrap(),
        )),
        SurfaceGeometry::Solved(S::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, 2.5).unwrap(),
        )),
        SurfaceGeometry::Solved(S::Cone(
            ConeSurface::try_new(origin, axis, reference, 2.5, 0.4, 1.0).unwrap(),
        )),
        SurfaceGeometry::Solved(S::Cone(
            ConeSurface::try_new(origin, axis, reference, 2.5, 0.75, 0.4).unwrap(),
        )),
        SurfaceGeometry::Solved(S::Sphere(
            SphereSurface::try_new(origin, axis, reference, 2.5).unwrap(),
        )),
        SurfaceGeometry::Solved(S::Torus(
            TorusSurface::try_new(origin, axis, reference, 7.0, 1.25).unwrap(),
        )),
    ];
    let points = [
        Point3::new(4.2, -1.1, 2.0),
        Point3::new(0.5, -5.0, -0.5),
        Point3::new(10.0, 3.0, -4.0),
    ];
    let rel = |a: f64, b: f64| (a - b).abs() / a.abs().max(b.abs()).max(1.0);
    for surface in &surfaces {
        for &point in &points {
            match (
                super::analytic_surface_foot(surface, point),
                reference_foot(surface, point),
            ) {
                (None, None) => {}
                (Some((got_p, got_n)), Some((want_p, want_n))) => {
                    for (a, b) in [
                        (got_p.x, want_p.x),
                        (got_p.y, want_p.y),
                        (got_p.z, want_p.z),
                        (got_n.x, want_n.x),
                        (got_n.y, want_n.y),
                        (got_n.z, want_n.z),
                    ] {
                        assert!(
                            rel(a, b) <= 1.0e-12,
                            "mismatch at {point:?}: rel {} ({a} vs {b})",
                            rel(a, b)
                        );
                    }
                }
                (got, want) => panic!("presence mismatch at {point:?}: {got:?} vs {want:?}"),
            }
        }
    }
}

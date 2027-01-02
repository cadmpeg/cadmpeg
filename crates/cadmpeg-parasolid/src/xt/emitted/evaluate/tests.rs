// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared carrier evaluation admission.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::math::Point3;

#[test]
fn a_surface_foot_converges_far_from_the_origin() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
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
fn local_nurbs_surface_foot_settles_far_from_origin_and_at_skew_corner() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::math::Point2;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

    // Part 1: curved NURBS patch translated far from origin (1 ULP >> 1e-13 mm).
    let shift = 1.0e7;
    let p = |x: f64, y: f64, z: f64| Point3::new(shift + x, shift + y, shift + z);
    let far_parabola = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![p(-1.0, -1.0, 0.1), p(-1.0, 1.0, 0.1)],
                vec![p(0.0, -1.0, -0.1), p(0.0, 1.0, -0.1)],
                vec![p(1.0, -1.0, 0.1), p(1.0, 1.0, 0.1)],
            ],
        },
        false,
    )
    .unwrap();
    let mut span_hint = None;
    let target = p(0.25, 0.3, 0.35);
    let (far_foot, _, far_uv) = super::local_nurbs_surface_foot(
        &ctx,
        &far_parabola,
        target,
        Point2::new(0.7, 0.2),
        &mut span_hint,
        true,
        super::CollapsedNormal::Shared,
    )
    .unwrap()
    .expect("far-from-origin foot should settle in float rounding");
    assert!(
        (far_uv.v - 0.65).abs() < 1.0e-5,
        "far_foot={far_foot:?} far_uv={far_uv:?}"
    );

    // Part 2: skew patch seeded at a corner where unconstrained Newton violates both U and V.
    let skew = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.8, 0.6, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.8, 0.6, 0.0)],
            ],
        },
        false,
    )
    .unwrap();
    let mut skew_hint = None;
    let (_, _, skew_uv) = super::local_nurbs_surface_foot(
        &ctx,
        &skew,
        Point3::new(1.9, -0.3, 0.0),
        Point2::new(1.0, 0.0),
        &mut skew_hint,
        false,
        super::CollapsedNormal::Shared,
    )
    .unwrap()
    .expect("corner foot should project along free edge");
    assert!(
        (skew_uv.u - 1.0).abs() < 1.0e-9 && (skew_uv.v - 0.54).abs() < 1.0e-9,
        "expected (1.0, 0.54), got {skew_uv:?}"
    );
}

/// The foot of `(-0.2, -0.7, 0.4)` on a degree-one surface whose rows along v
/// are `rows`, at the parameters `knots`, and its normal.
fn foot_on_rows(
    rows: Vec<Vec<Point3>>,
    knots: Vec<f64>,
) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, knots, false),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let point = Point3::new(-0.2, -0.7, 0.4);
    super::nurbs_surface_foot_seeded_hinted(
        &ctx,
        &surface,
        point,
        None,
        &mut None,
        super::CollapsedNormal::Shared,
    )
    .unwrap()
    .map(|(foot, normal, _)| (foot, normal))
}

#[test]
fn a_surface_foot_at_a_collapsed_edge_takes_the_limit_normal() {
    // A triangle in z = 0 whose edge v = 0 collapses to the origin, to within
    // rounding that leaves the plane: the partial along u there points out of
    // it at 45 degrees.
    let noise = 1.0e-13;
    let (foot, normal) = foot_on_rows(
        vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 3.0, 0.0)],
            vec![Point3::new(noise, 0.0, noise), Point3::new(3.0, 3.0, 0.0)],
        ],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .expect("the foot has a normal");
    assert!(foot.distance(Point3::new(0.0, 0.0, 0.0)) < 1e-9, "{foot:?}");
    assert!((normal.z - 1.0).abs() < 1e-9, "{normal:?}");
}

#[test]
fn a_surface_foot_at_a_pinch_between_two_sheets_has_no_normal() {
    // Two triangles meet at the origin, where v = 1 collapses between the
    // ends of the domain. The first lies in the plane x = 0 and the second in
    // z = 0, so the origin has two limit normals.
    let found = foot_on_rows(
        vec![
            vec![
                Point3::new(0.0, 3.0, 3.0),
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 3.0, 0.0),
            ],
            vec![
                Point3::new(0.0, 6.0, 3.0),
                Point3::new(1.0e-13, 0.0, 1.0e-13),
                Point3::new(3.0, 3.0, 0.0),
            ],
        ],
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
    );
    assert!(found.is_none(), "{found:?}");
}

/// The normal at `uv` of the B-spline surface with these axes and rows along v.
fn normal_at(
    [u_axis, v_axis]: [cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis; 2],
    rows: Vec<Vec<Point3>>,
    weights: Option<Vec<Vec<f64>>>,
    uv: (f64, f64),
    collapse: super::CollapsedNormal,
) -> Option<cadmpeg_ir::math::Vector3> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceLanes};
    let lanes = NurbsSurfaceLanes::new(rows, weights);
    let surface = NurbsSurface::from_lanes(u_axis, v_axis, lanes, false).unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let partials = super::nurbs_surface_partials(&ctx, &surface, uv.0, uv.1)
        .unwrap()
        .unwrap();
    let (du, dv) = (partials.du.get(), partials.dv.get());
    super::nurbs_surface_normal(&ctx, &surface, uv, du, dv, collapse).unwrap()
}

#[test]
fn the_apex_of_a_cone_has_a_normal_only_along_one_ruling() {
    use super::CollapsedNormal;
    use cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis;
    // A quarter of the cone z = r, whose edge v = 0 collapses to its apex.
    let apex = Point3::new(0.0, 0.0, 0.0);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let cone = |uv, collapse| {
        normal_at(
            [
                NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            ],
            vec![
                vec![apex, Point3::new(3.0, 0.0, 3.0)],
                vec![apex, Point3::new(3.0, 3.0, 3.0)],
                vec![apex, Point3::new(0.0, 3.0, 3.0)],
            ],
            Some(vec![vec![1.0; 2], vec![half; 2], vec![1.0; 2]]),
            uv,
            collapse,
        )
    };
    for u in [0.0, 0.3, 0.5, 1.0] {
        assert_eq!(cone((u, 0.0), CollapsedNormal::Shared), None, "{u}");
        // Each ruling has one normal along its whole length.
        let along = cone((u, 0.0), CollapsedNormal::AlongFoot).expect("the ruling's normal");
        let on = cone((u, 0.5), CollapsedNormal::Shared).expect("a regular point");
        assert!((along - on).norm() < 1e-9, "{u}: {along:?} {on:?}");
    }
}

#[test]
fn the_limit_normal_is_read_in_the_knot_span_at_the_collapsed_end() {
    use cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis;
    // The short span v < 1 lies in z = 0 and the long one after it turns up
    // into y = 3.
    let sheet = |pinch: bool, v: f64| {
        let middle = |x: f64| Point3::new(if pinch { 0.0 } else { x }, 3.0, 0.0);
        let first = |x: f64| Point3::new(if pinch { x } else { 0.0 }, 0.0, 0.0);
        normal_at(
            [
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0e6, 2.0e6], false),
            ],
            vec![
                vec![first(0.0), middle(0.0), Point3::new(0.0, 3.0, 3.0)],
                vec![first(3.0), middle(3.0), Point3::new(3.0, 3.0, 3.0)],
            ],
            None,
            (0.5, v),
            super::CollapsedNormal::Shared,
        )
    };
    let normal = sheet(false, 0.0).expect("the limit in the first span");
    assert!((normal.z - 1.0).abs() < 1e-9, "{normal:?}");
    // A pinch between the two spans has a normal on each side.
    assert_eq!(sheet(true, 1.0), None);
}

#[test]
fn elliptic_cone_foot_at_apex_height_matches_ir_nearest_point() {
    use cadmpeg_ir::geometry::analytic::ConeSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;

    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        0.5,
        std::f64::consts::FRAC_PI_4,
    )
    .unwrap();
    let solved = SolvedSurfaceGeometry::Cone(cone);
    let query = Point3::new(2.0, 0.0, -1.0);
    let expected_foot = solved.nearest_point(query).unwrap().get();
    let expected_normal = *solved.normal_at(expected_foot).unwrap().as_raw();
    let (foot, normal) = super::analytic_surface_foot(&SurfaceGeometry::Solved(solved), query)
        .expect("elliptic cone apex-height foot");
    assert!(
        foot.distance(expected_foot) < 1.0e-9,
        "{foot:?} vs {expected_foot:?}"
    );
    assert!(
        (normal - expected_normal).norm() < 1.0e-9,
        "{normal:?} vs {expected_normal:?}"
    );
}

#[test]
fn hoisted_elliptic_cone_keeps_latched_nappe_past_apex() {
    use cadmpeg_ir::geometry::analytic::{ConeSurface, Nappe};
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};
    // Apex at z = -10.0 (radius 10.0, half_angle = pi/4, ratio = 1.5 -> hits fallback Cone arm).
    let cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            1.5,
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap(),
    );
    let hoisted = super::HoistedFoot::new_solved(&cone).expect("hoisted elliptic cone");
    let first = Point3::new(10.0, 0.0, 0.0);
    assert_eq!(cone.nappe_at(first), Some(Nappe::Positive));
    let (foot0, _) = hoisted.foot_solved(&cone, first).expect("first foot");
    assert_eq!(cone.nappe_at(foot0), Some(Nappe::Positive));
    // Point slightly past the apex on the negative side: unpinned nearest_point flips to Negative.
    // On an elliptic cone, `foot(_, Some(Nappe::Positive))` refuses to flip and returns None.
    let past_apex = Point3::new(3.0, 0.0, -10.5);
    let unpinned = cone.nearest_point(past_apex).unwrap().get();
    assert_eq!(cone.nappe_at(unpinned), Some(Nappe::Negative));
    assert!(
        hoisted.foot_solved(&cone, past_apex).is_none(),
        "elliptic cone fallback arm must not flip onto the Negative nappe"
    );
    // Circular cone with half_angle > pi/2 (cos_alpha < 0) also hits the fallback Cone arm
    // and keeps returning a foot on the latched Positive nappe past the apex.
    let obtuse_cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            1.0,
            3.0 * std::f64::consts::FRAC_PI_4,
        )
        .unwrap(),
    );
    let obtuse_hoisted = super::HoistedFoot::new_solved(&obtuse_cone).expect("obtuse cone");
    let first_obtuse = Point3::new(10.0, 0.0, 0.0);
    assert_eq!(obtuse_cone.nappe_at(first_obtuse), Some(Nappe::Positive));
    assert!(obtuse_hoisted
        .foot_solved(&obtuse_cone, first_obtuse)
        .is_some());
    let past_obtuse = Point3::new(3.0, 0.0, 10.5);
    let unpinned_obtuse = obtuse_cone.nearest_point(past_obtuse).unwrap().get();
    assert_eq!(obtuse_cone.nappe_at(unpinned_obtuse), Some(Nappe::Negative));
    let (foot_obtuse, _) = obtuse_hoisted
        .foot_solved(&obtuse_cone, past_obtuse)
        .expect("obtuse cone keeps Positive foot");
    assert_eq!(
        obtuse_cone.nappe_at(foot_obtuse),
        Some(Nappe::Positive),
        "obtuse fallback Cone arm must keep the latched Positive nappe: got {foot_obtuse:?}"
    );
}

fn axis_frame() -> (cadmpeg_ir::math::Vector3, cadmpeg_ir::math::Vector3) {
    (
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
    )
}

#[test]
fn a_placed_analytic_surface_has_a_foot() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry};
    let (axis, reference) = axis_frame();
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis, reference, 2.0).unwrap(),
    );
    let shift = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let placed = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(cylinder), shift).unwrap(),
    ));
    let (foot, normal) = super::analytic_surface_foot(&placed, Point3::new(13.0, 0.0, 1.0))
        .expect("a rigid placement keeps the foot");
    assert!(foot.distance(Point3::new(12.0, 0.0, 1.0)) < 1e-12);
    assert!((normal.x - 1.0).abs() < 1e-12);
}

#[test]
fn a_foot_on_a_spindle_torus_is_on_the_nearer_sheet() {
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let (axis, reference) = axis_frame();
    let solved = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis, reference, 1.0, 2.0).unwrap(),
    );
    let surface = SurfaceGeometry::Solved(solved.clone());
    for point in [
        Point3::new(0.2, 0.0, 1.5),
        Point3::new(0.5, 0.0, 0.3),
        Point3::new(-0.1, 0.2, -1.0),
    ] {
        let nearest = solved.nearest_point(point).expect("nearest").get();
        let (foot, _) = super::analytic_surface_foot(&surface, point).expect("foot");
        assert!(
            (foot.distance(point) - nearest.distance(point)).abs() < 1e-9,
            "{point:?}: {foot:?} {nearest:?}"
        );
    }
}

#[test]
fn a_point_within_rounding_of_an_axis_or_at_a_center_has_no_foot() {
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, SphereSurface};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let (axis, reference) = axis_frame();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, reference, 5.0).unwrap(),
    ));
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(Point3::new(10.0, 0.0, 0.0), axis, reference, 5.0).unwrap(),
    ));
    assert_eq!(
        super::analytic_surface_foot(&cylinder, Point3::new(1.0e-15, 0.0, 1.0)),
        None
    );
    assert_eq!(
        super::analytic_surface_foot(&sphere, Point3::new(10.0, 0.0, 0.0)),
        None
    );
}

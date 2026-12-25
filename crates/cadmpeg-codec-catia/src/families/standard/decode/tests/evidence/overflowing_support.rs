use super::{
    native_support_circle_param_range, standard_native_support_endpoint_pair, PcurveGeometry,
    Point, Point2, Point3, PointId, SolvedSurfaceGeometry, StandardEdgeSupport, SurfaceGeometry,
    Vector3,
};

/// A unit-radius cone about +Z whose cross-section radius overflows at
/// v = 1e308, with the pcurve that lifts onto its unit circle and the pcurve
/// that lifts to points without finite coordinates.
fn overflowing_cone_support(parameter_range: [f64; 2]) -> StandardEdgeSupport {
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            1.0,
            1.5,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let line = |origin_v: f64| {
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, origin_v),
                Point2::new(1.0, 0.0),
            )
            .expect("valid LinePcurve fixture"),
        )
    };
    StandardEdgeSupport {
        surface_object_ids: [20, 21],
        carriers: [
            crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(cone.clone()),
            crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(cone),
        ],
        charts: <[_; 2]>::default(),
        pcurves: [line(0.0), line(1.0e308)],
        parameter_range,
    }
}

#[test]
fn native_support_helpers_preserve_session_depth_refusal() {
    use cadmpeg_core::decode::ResourceDimension;
    let native = overflowing_cone_support([0.0, 1.5 * std::f64::consts::PI]);
    crate::test_support::with_depth_limit(0, |ctx| {
        assert_eq!(
            standard_native_support_endpoint_pair(ctx, &native, &[], [0, 0]),
            Ok(None)
        );
        assert_eq!(ctx.resource_refusal(), None);
    });
    let points = [Point::new(
        PointId::mint("catia:test:point#depth-trigger").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
            .expect("finite depth-trigger point"),
        None,
    )];
    for circle in [false, true] {
        crate::test_support::with_depth_limit(0, |ctx| {
            let limit = if circle {
                native_support_circle_param_range(
                    ctx,
                    &native,
                    Point3::new(0.0, 0.0, 0.0),
                    1.0,
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    [Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, -1.0, 0.0)],
                )
                .expect_err("first evaluator frame refuses")
            } else {
                standard_native_support_endpoint_pair(ctx, &native, &points, [0, 0])
                    .expect_err("first evaluator frame refuses")
            };
            assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
            assert_eq!((limit.limit, limit.used, limit.additional), (0, 0, 1));
            assert_eq!(ctx.resource_refusal(), Some(limit));
        });
    }
}

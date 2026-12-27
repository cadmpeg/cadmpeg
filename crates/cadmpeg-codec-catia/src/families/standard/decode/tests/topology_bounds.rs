#[test]
fn standard_topology_entity_limit_propagates_before_fallback() {
    super::assert_standard_entity_refusal(
        &crate::test_support::test_container::tetrahedron_topology_catpart(),
        20,
    );
}

#[test]
fn limit_curve_point_search_keeps_second_within_tolerance_passage_on_one_span() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;
    let curve = NurbsCurve::from_lanes(
        5,
        vec![0.0; 6]
            .into_iter()
            .chain(vec![1.0; 6])
            .collect::<Vec<f64>>(),
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(10.0, -10.0, 0.0),
            Point3::new(10.0, -10.0, 0.0),
            Point3::new(5.0e-4, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("degree-5 span");
    let found = super::super::standard_limit_curve_point_parameter(
        &curve,
        Point3::new(0.0, 0.0, 0.0),
        2.0e-3,
    )
    .expect("search within node cap");
    assert_eq!(
        found, None,
        "second within-tolerance endpoint on same span must stay ambiguous"
    );
}

#[test]
fn select_journal_plane_rejects_parallel_plane_at_different_offset() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    let approx = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("approx");
    let journal = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("journal");
    let chosen = super::super::select_journal_or_trim_plane(
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            approx,
        ))),
        Some(&journal),
    );
    let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) = chosen else {
        panic!("expected plane");
    };
    assert!(
        (plane.origin().get().z - 0.0).abs() < 1.0e-6,
        "parallel journal plane at z=10 must not replace trim plane at z=0"
    );
}

#[test]
fn owner_matches_a5_carrier_uses_parameter_scale_tolerance() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::math::Point3;
    let surface_on = |hi: f64| {
        NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, hi, hi], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, hi, hi], false),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
            },
            false,
        )
        .expect("surface")
    };
    let tail_with = |lo: f64, hi: f64| {
        crate::families::owner_numeric_tail::CatiaOwnerNumericTail::new(
            [0; 5],
            [lo, 0.0],
            [hi, hi],
            [[0.0_f32, 1.0], [0.0, 1.0], [0.0, 1.0]],
        )
        .expect("tail")
    };
    let (wide_ok, tiny_ok) = crate::test_support::with_service_context(|ctx| {
        (
            super::super::owner_matches_a5_carrier(
                ctx,
                &tail_with(-0.05, 1.0e8),
                &surface_on(1.0e8),
            ),
            super::super::owner_matches_a5_carrier(
                ctx,
                &tail_with(-0.001, 1.0e-3),
                &surface_on(1.0e-3),
            ),
        )
    });
    assert!(
        wide_ok.expect("ok"),
        "relative 5e-10 rounding on [0, 1e8] domain must match"
    );
    assert!(
        !tiny_ok.expect("ok"),
        "-0.001 outside [0, 1e-3] domain must be rejected"
    );
}

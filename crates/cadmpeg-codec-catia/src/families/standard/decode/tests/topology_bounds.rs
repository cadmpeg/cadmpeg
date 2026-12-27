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
    let (chosen, disagreement) = super::super::select_journal_or_trim_plane(
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            approx,
        ))),
        Some(&journal),
    );
    assert!(
        disagreement.is_some(),
        "parallel journal plane at z=10 must report disagreement against trim plane at z=0"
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
fn merge_standard_population_outputs_keeps_good_and_isolates_collision() {
    use crate::coverage;
    use crate::face_family::FaceFamilies;
    use crate::families::FamilyOutput;
    use crate::loss::CatiaLossCode;
    use crate::nurbs::LaneRefusals;
    use cadmpeg_ir::annotations::{AnnotationBuilder, Exactness};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::report::decode::DecodeReport;
    use cadmpeg_ir::unknown::UnknownRecords;

    let make_pop = |surf_name: &str, prov_id: &str, prov_offset: u64, attached: usize| {
        let mut ir = CadIr::empty();
        let id = SurfaceId::mint(surf_name).expect("id");
        ir.geometry.surfaces.push(Surface::new(
            id,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        let mut builder = AnnotationBuilder::new();
        builder
            .provenance(prov_id, "test", Some(prov_offset), None)
            .expect("prov");
        builder
            .exactness(prov_id, Exactness::ByteExact)
            .expect("exact");
        let mut report = DecodeReport::empty(cadmpeg_core::decode::DecodeDepth::Design);
        report
            .coverage
            .record(coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT, attached);
        report
            .coverage
            .record(coverage::ATTEMPTED_STANDARD_TOPOLOGY_COUNT, 1);
        report
            .coverage
            .record(coverage::STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT, 3);
        FamilyOutput {
            ir,
            report,
            annotations: builder.build(),
            unknowns: UnknownRecords::default(),
            given_up: Vec::new(),
            admitted_model_entities: 5,
            face_families: FaceFamilies::default(),
        }
    };

    let mut merged = make_pop("catia:standard:surf#0", "catia:standard:surf#0", 1, 1);
    let good = make_pop("catia:standard:surf#0", "catia:standard:surf#0", 2, 1);
    // Collides with merged's un-rescoped shared provenance key "catia:shared:dup".
    let mut bad = make_pop("catia:standard:surf#0", "catia:shared:dup", 3, 1);
    let mut bad_builder = AnnotationBuilder::resume(bad.annotations);
    bad_builder
        .provenance("catia:standard:surf#0", "test", Some(3), None)
        .expect("prov");
    bad.annotations = bad_builder.build();
    let mut merged_builder = AnnotationBuilder::resume(merged.annotations);
    merged_builder
        .provenance("catia:shared:dup", "test", Some(10), None)
        .expect("prov");
    merged.annotations = merged_builder.build();
    let mut bad_builder = AnnotationBuilder::resume(bad.annotations);
    bad_builder
        .provenance("catia:standard:population-2/surf#0", "test", Some(99), None)
        .expect("prov");
    bad.annotations = bad_builder.build();
    let mut merged_builder = AnnotationBuilder::resume(merged.annotations);
    merged_builder
        .provenance("catia:standard:population-2/surf#0", "test", Some(98), None)
        .expect("prov");
    merged.annotations = merged_builder.build();

    let mut refusal = LaneRefusals::new();
    let attached = crate::test_support::with_service_context(|ctx| {
        super::super::merge_standard_population_outputs(
            ctx,
            &mut merged,
            vec![good, bad],
            &mut refusal,
        )
    })
    .expect("merge ok");
    assert_eq!(
        attached, 2,
        "colliding population must not count as attached"
    );
    assert_eq!(
        merged.ir.geometry.surfaces.len(),
        2,
        "colliding population must leave no partial surface in merged IR"
    );
    assert_eq!(
        merged.admitted_model_entities, 10,
        "colliding population must not inflate admitted entity count"
    );
    assert_eq!(
        merged
            .report
            .coverage
            .get(coverage::ATTEMPTED_STANDARD_TOPOLOGY_COUNT.as_str())
            .copied(),
        Some(2),
        "colliding population must not inflate coverage"
    );
    let codes: Vec<_> = refusal.take_notes().into_iter().map(|n| n.code).collect();
    assert!(codes.contains(&CatiaLossCode::SourceAnnotationCollision.kind()));
    assert!(codes.contains(&CatiaLossCode::TopologyFbbRowsWithheld.kind()));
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

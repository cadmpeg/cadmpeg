// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::math::Point2;

fn with_context<T>(run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        b"",
        &cadmpeg_core::decode::DecodePolicy::service(),
        run,
    )
}
fn plane() -> (cadmpeg_ir::CadIr, SurfaceId) {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let id = SurfaceId::mint("test:audit:surface#1").unwrap();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    (ir, id)
}
#[track_caller]
fn declared_fit(ir: &cadmpeg_ir::CadIr, id: &SurfaceId, pcurve: &PcurveGeometry) -> Option<f64> {
    pcurve_declared_endpoint_fit_directed(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ModelIndex::new_model_only(ir),
        id,
        pcurve,
        [-1., 1.],
        Point3::new(0., 0., 0.),
        Point3::new(7., 7., 7.),
    )
    .expect("compute the pcurve declared endpoint fit directed")
}

#[test]
fn numerical_0922b_pcurve_knot_units() {
    let (ir, id) = plane();
    let index = ModelIndex::new_model_only(&ir);
    for d in [1., 1e9] {
        let p = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0., 0., d, d],
                vec![Point2::new(0., 0.), Point2::new(1., 0.)],
                None,
                false,
            )
            .unwrap(),
        };
        let seeds = with_context(|ctx| {
            pcurve_selection_seeds(&index, &id, &p, &ir.geometry.surfaces[0].geometry, ctx)
        })
        .expect("seed collection fits policy");
        let r = pcurve_surface_closest(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &index,
            &id,
            &p,
            Point3::new(0.3, 0., 0.),
            &seeds,
        )
        .expect("compute the pcurve surface closest")
        .unwrap();
        println!("STEP d{d:e}, result{r:?}, x={}", r.1 / d);
        assert!(r.0 < 1e-14);
        assert!((r.1 / d - 0.3).abs() < 1e-14);
    }
}

#[test]
fn pcurve_selection_keeps_interior_knots_and_seeds_in_a_wide_finite_domain() {
    let (ir, id) = plane();
    let index = ModelIndex::new_model_only(&ir);
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![-f64::MAX, -f64::MAX, 0.0, f64::MAX, f64::MAX],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(2.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    let mut fractions = Vec::new();
    with_context(|ctx| {
        pcurve_parameter_break_fractions(&pcurve, [-f64::MAX, f64::MAX], &mut fractions, ctx)
    })
    .expect("break fractions fit policy");
    assert_eq!(fractions, vec![0.5]);
    let seeds = with_context(|ctx| {
        pcurve_selection_seeds(&index, &id, &pcurve, &ir.geometry.surfaces[0].geometry, ctx)
    })
    .expect("seed collection fits policy");
    assert!(seeds
        .iter()
        .any(|seed| (seed / f64::MAX + 0.5).abs() < f64::EPSILON));
    assert!(seeds.iter().all(|seed| seed.is_finite()));
}

#[test]
fn periodic_surface_selection_keeps_quarter_seeds_across_a_wide_domain() {
    let max = f64::MAX;
    let mut ir = cadmpeg_ir::CadIr::empty();
    let id = SurfaceId::mint("test:audit:surface#wide-periodic").expect("surface id");
    let surface = cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![-max, -max, max, max], true),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("wide periodic surface");
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        source_object: None,
    });
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .expect("line pcurve"),
    );
    let index = ModelIndex::new_model_only(&ir);
    let seeds = with_context(|ctx| {
        pcurve_selection_seeds(&index, &id, &pcurve, &ir.geometry.surfaces[0].geometry, ctx)
    })
    .expect("seed collection fits policy");
    assert!(seeds
        .iter()
        .any(|seed| (seed / max + 0.5).abs() <= 8.0 * f64::EPSILON));
    assert!(seeds
        .iter()
        .any(|seed| (seed / max - 0.5).abs() <= 8.0 * f64::EPSILON));
}

#[test]
fn pcurve_locus_accepts_a_wide_finite_line_parameter_interval() {
    let (mut ir, surface_id) = plane();
    let curve_id = CurveId::from(ids::data(kind!("curve"), 54));
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: curve_id,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("finite line"),
        )),
        source_object: None,
    });
    let index = ModelIndex::new_model_only(&ir);
    let (exchange, _) = crate::test_support::with_service_context(
        include_bytes!("../../../../tests/fixtures/ap214_sheet.p21"),
        crate::parse::parse_inner,
    )
    .expect("STEP fixture parses");
    let edge = EdgeDef::Curve {
        start: 1,
        end: 2,
        curve: 54,
        same: true,
    };
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .expect("finite pcurve"),
    );
    let lower = -9.0e307;
    let upper = 9.0e307;
    assert!(with_context(|ctx| pcurve_locus_witness(
        &index,
        &exchange,
        &edge,
        &surface_id,
        &pcurve,
        super::super::PcurveWitness {
            endpoint: PcurveEndpointFit {
                start_parameter: lower,
                end_parameter: upper,
                max_residual: 0.0,
            },
            curve_start: Point3::new(lower, 0.0, 0.0),
            curve_end: Point3::new(upper, 0.0, 0.0),
            bound: COINCIDENCE_TOLERANCE
        },
        ctx
    ))
    .expect("compute the pcurve locus witness"));
}

#[test]
fn pcurve_locus_finds_an_interior_curve_branch_near_the_float_limit() {
    let (mut ir, surface_id) = plane();
    let curve_id = CurveId::from(ids::data(kind!("curve"), 54));
    let lower = f64::MAX * 0.5;
    let upper = f64::MAX;
    let control_count = 2049;
    let mut knots = vec![lower, lower];
    knots.extend((1..control_count - 1).map(|index| {
        cadmpeg_ir::math::interpolate(
            lower,
            upper,
            cadmpeg_core::convert::f64_from_index(index).expect("test index is exact")
                / cadmpeg_core::convert::f64_from_index(control_count - 1)
                    .expect("test control count is exact"),
        )
        .expect("finite interior knot")
        .get()
    }));
    knots.extend([upper, upper]);
    let controls = (0..control_count)
        .map(|index| Point3::new(if index == control_count / 2 { 1.0 } else { 0.0 }, 0.0, 0.0))
        .collect();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, controls, None, false)
                .expect("finite many-span curve"),
        )),
        source_object: None,
    });
    let index = ModelIndex::new_model_only(&ir);
    let midpoint = lower.midpoint(upper);
    for x in [0.5, 0.6] {
        assert!(curve_parameter_near_point(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &index,
            &curve_id,
            Point3::new(x, 0.0, 0.0),
            &[midpoint],
            COINCIDENCE_TOLERANCE,
        )
        .expect("compute the curve parameter near point")
        .is_some());
    }
    let (exchange, _) = crate::test_support::with_service_context(
        include_bytes!("../../../../tests/fixtures/ap214_sheet.p21"),
        crate::parse::parse_inner,
    )
    .expect("STEP fixture parses");
    let edge = EdgeDef::Curve {
        start: 1,
        end: 2,
        curve: 54,
        same: true,
    };
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .expect("finite pcurve"),
    );
    assert!(with_context(|ctx| pcurve_locus_witness(
        &index,
        &exchange,
        &edge,
        &surface_id,
        &pcurve,
        super::super::PcurveWitness {
            endpoint: PcurveEndpointFit {
                start_parameter: 0.5,
                end_parameter: 0.6,
                max_residual: 0.0,
            },
            curve_start: Point3::new(0.5, 0.0, 0.0),
            curve_end: Point3::new(0.6, 0.0, 0.0),
            bound: COINCIDENCE_TOLERANCE
        },
        ctx
    ))
    .expect("compute the pcurve locus witness"));
}

#[test]
fn numerical_0922b_pcurve_retains_finite_seed_when_step_overflows() {
    let (ir, id) = plane();
    let index = ModelIndex::new_model_only(&ir);
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0., 0., 1., 1.],
            vec![Point2::new(0., 0.), Point2::new(1e-200, 0.)],
            None,
            false,
        )
        .unwrap(),
    };
    assert_eq!(
        mapped_pcurve_closest(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &index,
            &id,
            &pcurve,
            Point3::new(1e200, 0., 0.),
            0.,
            COINCIDENCE_TOLERANCE,
        )
        .expect("compute the mapped pcurve closest"),
        Some((1e200, 0.))
    );
}

fn plane_at(origin_x: f64) -> (cadmpeg_ir::CadIr, SurfaceId) {
    let (mut ir, id) = plane();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(origin_x, 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        )
        .unwrap(),
    ));
    (ir, id)
}

#[test]
fn a_declared_pcurve_fit_with_an_overflowing_end_is_measured_at_its_finite_end() {
    let (ir, id) = plane_at(f64::MAX);
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0., 0.),
            Point2::new(f64::MAX, 0.),
        )
        .unwrap(),
    );
    assert_eq!(declared_fit(&ir, &id, &pcurve), Some(0.));
}

#[test]
fn the_mapped_pcurve_search_halves_a_step_whose_point_overflows() {
    let (ir, id) = plane_at(1.78e308);
    let index = ModelIndex::new_model_only(&ir);
    let parabola = PcurveGeometry::Parabola(
        cadmpeg_ir::geometry::pcurve::ParabolaPcurve::try_new(
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(0., 1.),
            0.25,
        )
        .unwrap(),
    );
    let target_parameter = 1.2e153;
    let target = Point3::new(
        1.78e308 + target_parameter * target_parameter,
        target_parameter,
        0.,
    );
    let (error, parameter) = mapped_pcurve_closest(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &index,
        &id,
        &parabola,
        target,
        1e152,
        COINCIDENCE_TOLERANCE,
    )
    .expect("compute the mapped pcurve closest")
    .unwrap();
    assert!(
        (parameter / target_parameter - 1.).abs() < 1e-6,
        "{parameter}"
    );
    assert!(error < 1e300, "{error}");
}

#[test]
fn a_declared_pcurve_fit_with_an_overflowing_placed_end_misses_by_an_infinite_distance() {
    let (mut ir, id) = plane();
    let SurfaceGeometry::Solved(plane) = ir.geometry.surfaces[0].geometry.clone() else {
        panic!("the plane fixture is solved");
    };
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(
            Box::new(plane),
            cadmpeg_ir::transform::Transform::affine([
                [1., 0., 0., f64::MAX],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.],
            ])
            .unwrap(),
        )
        .unwrap(),
    ));
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0., 0.),
            Point2::new(f64::MAX, 0.),
        )
        .unwrap(),
    );
    assert_eq!(declared_fit(&ir, &id, &pcurve), Some(f64::INFINITY));
}

#[test]
fn a_declared_pcurve_fit_with_an_overflowing_line_end_is_measured_at_its_finite_end() {
    let (ir, id) = plane();
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(f64::MAX, 0.),
            Point2::new(f64::MAX, 0.),
        )
        .unwrap(),
    );
    assert_eq!(declared_fit(&ir, &id, &pcurve), Some(0.));
}

#[test]
fn certified_pcurve_endpoint_does_not_repeat_tangents_or_seed_searches() {
    let (ir, id) = plane();
    let index = ModelIndex::new_model_only(&ir);
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).unwrap();
    assert_eq!(
        pcurve_surface_closest(
            &ctx,
            &index,
            &id,
            &pcurve,
            Point3::new(0.0, 0.0, 0.0),
            &[0.0; 1_000],
        )
        .unwrap(),
        Some((0.0, 0.0))
    );
    assert!(ctx.finish_session().is_ok());
    let off_surface = mapped_pcurve_closest(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &index,
        &id,
        &pcurve,
        Point3::new(0.0, 0.0, 1.0),
        0.0,
        COINCIDENCE_TOLERANCE,
    )
    .unwrap()
    .unwrap();
    assert_eq!(off_surface, (1.0, 0.0));
}

#[test]
fn established_curve_locus_witness_does_not_repeat_other_seed_inversions() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let curve = &ir.geometry.curves[0];
    let index = ModelIndex::new_model_only(&ir);
    let point = model_curve_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        &curve.id,
        0.0,
    )
    .unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let seeds = (0..100)
        .map(|seed| cadmpeg_core::convert::f64_from_index(seed).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        curve_parameter_near_point(
            &ctx,
            &index,
            &curve.id,
            point.get(),
            &seeds,
            COINCIDENCE_TOLERANCE
        )
        .unwrap(),
        Some(0.0)
    );
}

#[test]
fn a_boundary_foot_is_found_in_a_narrow_pocket_of_a_meridian() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::Vector3;

    // Meridian over [0, 1]: narrow inward pocket at v = 0.125 (r = 2, z = 5)
    // between 5x5 grid rows v = 0 and v = 0.25, while v = 0.5 is at (r = 10, z = 5),
    // a closer local minimum for a 5x5 uniform grid.
    let poles = vec![
        Point3::new(10.0, 0.0, 0.0),  // v = 0.0
        Point3::new(10.0, 0.0, 0.0),  // v = 0.0625
        Point3::new(2.0, 0.0, 5.0),   // v = 0.125 (target pocket)
        Point3::new(10.0, 0.0, 0.0),  // v = 0.1875
        Point3::new(10.0, 0.0, 0.0),  // v = 0.25
        Point3::new(10.0, 0.0, 2.5),  // v = 0.375
        Point3::new(10.0, 0.0, 5.0),  // v = 0.5 (decoy local minimum)
        Point3::new(10.0, 0.0, 7.5),  // v = 0.625
        Point3::new(10.0, 0.0, 10.0), // v = 0.75
        Point3::new(10.0, 0.0, 12.5), // v = 0.875
        Point3::new(10.0, 0.0, 15.0), // v = 1.0
    ];
    let knots = vec![
        0.0, 0.0, 0.0625, 0.125, 0.1875, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0, 1.0,
    ];
    let meridian = NurbsCurve::from_lanes(1, knots, poles, None, false).unwrap();

    let mut ir = CadIr::empty();
    let directrix = CurveId::mint("step:test:curve#meridian").unwrap();
    ir.geometry.curves.push(Curve {
        id: directrix.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(meridian)),
        parameter_range: None,
        source_object: None,
    });
    let surface_id = SurfaceId::mint("step:test:surface#rev").unwrap();
    let proc_id = ProceduralSurfaceId::mint("step:test:proc#rev").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: proc_id.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        proc_id,
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                directrix,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        None,
    ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).unwrap();
    let exchange = crate::parse::parse_header(
        b"ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','2026-01-01T00:00:00',(''),(''),'','','');FILE_SCHEMA(('AP214'));ENDSEC;DATA;ENDSEC;END-ISO-10303-21;",
        &ctx,
    )
    .unwrap();
    let index = ModelIndex::new_model_only(&ir);
    let sources = super::super::CurveBoundedSources {
        exchange: &exchange,
        index: &index,
        tolerance: 1.0e-6,
        ctx: &ctx,
    };
    for turn in [0.7, 4.0] {
        let target = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(&ctx),
            &index,
            &surface_id,
            turn,
            0.125,
        )
        .unwrap()
        .get();
        let uv = super::super::boundary_surface_foot(
            &surface_id,
            [Some([0.0, std::f64::consts::TAU]), Some([0.0, 1.0])],
            target,
            None,
            sources,
        )
        .unwrap()
        .expect("the search along the directrix finds the narrow pocket");
        assert!((uv.u - turn).abs() < 1.0e-5, "{uv:?}");
        assert!((uv.v - 0.125).abs() < 1.0e-5, "{uv:?}");
    }
}

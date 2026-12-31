// SPDX-License-Identifier: Apache-2.0
//! Support-UV admission, completion, and invalidation tests.

use std::collections::{BTreeMap, BTreeSet};

use super::super::geometry_work::GeometryWorkBudget;
use super::super::intersection::SupportUvLane;
use super::{
    complete_support_uv_with_budget_and_endpoint_witnesses, ordered_support_uv_seed_candidates,
    support_uv_lane_matches_surface_with_budget,
    unseeded_nurbs_surface_parameters_with_index_and_budget, MAX_SUPPORT_UV_LANE_GEOMETRY_WORK,
    MAX_SUPPORT_UV_SAMPLES,
};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;

#[test]
fn distinct_chart_endpoints_reject_constant_uv_even_with_loose_fit() {
    crate::test_support::with_decode_context(|ctx| {
        let surface = SurfaceId::mint("test:model:entity#synthetic:cached-plane").unwrap();
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                surface.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0., 0., 0.),
                        cadmpeg_ir::math::Vector3::new(0., 0., 1.),
                        cadmpeg_ir::math::Vector3::new(1., 0., 0.),
                    )
                    .unwrap(),
                )),
            ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, 10_000);
        let support_budget = WorkBudget::new(100);
        let chart = [Point3::new(0., 0., 0.), Point3::new(2., 0., 0.)];
        let constant = SupportUvLane::new(vec![[0., 0.], [0., 0.]], 2).unwrap();
        assert!(super::validated_serialized_values_lane_with_budget(
            &index,
            &surface,
            &chart,
            10.,
            Some(&constant),
            (&budget, &support_budget),
        )
        .unwrap()
        .is_none());
        let values = SupportUvLane::new(vec![[0., 0.], [0.002, 0.]], 2).unwrap();
        let retained = values.clone();
        let admitted = super::validated_serialized_values_lane_with_budget(
            &index,
            &surface,
            &chart,
            10.,
            Some(&values),
            (&budget, &support_budget),
        )
        .unwrap()
        .unwrap();
        assert_eq!(values, retained);
        assert_eq!(admitted, [Point2::new(0., 0.), Point2::new(2., 0.)]);
        assert!(!super::support_uv_spans_chart(&admitted[..1], &chart));
        assert!(!super::support_uv_spans_chart(
            &[Point2::new(1., 1.); 2],
            &chart,
        ));
        assert!(super::support_uv_spans_chart(
            &[Point2::new(1., 1.); 2],
            &[chart[0], chart[0]],
        ));
        assert!(!super::support_uv_spans_chart(
            &[Point2::new(1., 1.); 3],
            &[chart[0], chart[1], chart[0]],
        ));
        assert!(super::support_uv_spans_chart(
            &[Point2::new(1., 1.); 3],
            &[chart[0]; 3],
        ));
        let exact_budget = WorkBudget::new(2);
        assert!(super::validated_serialized_values_lane_with_budget(
            &index,
            &surface,
            &chart,
            10.,
            Some(&values),
            (&budget, &exact_budget),
        )
        .unwrap()
        .is_some());
        assert_eq!(exact_budget.remaining(), 0);
        assert!(super::validated_serialized_values_lane_with_budget(
            &index,
            &surface,
            &chart,
            10.,
            Some(&values),
            (&budget, &exact_budget),
        )
        .unwrap()
        .is_none());
        let short_budget = WorkBudget::new(1);
        assert!(super::validated_serialized_values_lane_with_budget(
            &index,
            &surface,
            &chart,
            10.,
            Some(&values),
            (&budget, &short_budget),
        )
        .unwrap()
        .is_none());
        assert!(short_budget.exhausted());
        let constant_pcurve =
            super::linear_pcurve_geometry(&[0., 1.], &[Point2::new(0., 0.); 2], [None, None])
                .unwrap();
        assert!(super::constant_pcurve_contradicts_chart(
            &constant_pcurve,
            &chart
        ));
        assert!(!super::constant_pcurve_contradicts_chart(
            &constant_pcurve,
            &[chart[0], chart[0]],
        ));
        let spanning_pcurve = super::linear_pcurve_geometry(
            &[0., 1., 2.],
            &[
                Point2::new(0., 0.),
                Point2::new(1., 0.),
                Point2::new(0., 0.),
            ],
            [None, None],
        )
        .unwrap();
        assert!(!super::constant_pcurve_contradicts_chart(
            &spanning_pcurve,
            &chart
        ));
        let wrong = SupportUvLane::new(vec![[0., 1.], [0.002, 1.]], 2).unwrap();
        assert!(super::validated_serialized_values_lane_with_budget(
            &index,
            &surface,
            &chart,
            0.001,
            Some(&wrong),
            (&budget, &support_budget),
        )
        .unwrap()
        .is_none());
    });
}

#[test]
fn linear_offset_continuation_precedes_unvalidated_serialized_seeds() {
    let serialized = [
        Some(Point2::new(1.0, 1.0)),
        Some(Point2::new(2.0, 2.0)),
        Some(Point2::new(3.0, 3.0)),
        Some(Point2::new(4.0, 4.0)),
    ];
    let continuation = Some(Point2::new(6.0, 6.0));

    let seeds = |linear_offset_surface| {
        ordered_support_uv_seed_candidates(serialized, None, continuation, linear_offset_surface)
            .map(|(seed, _)| seed)
    };
    assert_eq!(
        seeds(true),
        [
            continuation,
            serialized[0],
            serialized[1],
            serialized[2],
            serialized[3],
            None,
        ]
    );
    assert_eq!(
        seeds(false),
        [
            serialized[0],
            serialized[1],
            serialized[2],
            serialized[3],
            continuation,
            None,
        ]
    );
}

#[test]
fn oversized_serialized_lane_is_declined_before_geometry_work() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let surface_id =
            SurfaceId::mint("test:model:entity#synthetic:support-plane").expect("identity grammar");
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let points = [Point3::new(0.0, 0.0, 0.0)].repeat(MAX_SUPPORT_UV_SAMPLES + 1);
        let values = SupportUvLane::new(
            [[0.0, 0.0]].repeat(MAX_SUPPORT_UV_SAMPLES + 1),
            points.len(),
        )
        .unwrap();
        let geometry_budget = GeometryWorkBudget::from_context(geometry_ctx, 1);

        assert!(!support_uv_lane_matches_surface_with_budget(
            &index,
            &surface_id,
            &points,
            0.0,
            Some(&values),
            &geometry_budget,
        )
        .expect("evaluation stays within session limits"));
        assert_eq!(geometry_budget.remaining(), 1);
    });
}

#[test]
fn a_spun_surf_lane_states_the_profile_parameter_then_the_angle() {
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry, SolvedCurveGeometry,
    };
    use cadmpeg_ir::math::Vector3;
    crate::test_support::with_decode_context(|geometry_ctx| {
        let directrix =
            cadmpeg_ir::ids::CurveId::mint("test:model:curve#profile").expect("identity");
        let construction =
            cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:spin#0").expect("identity");
        let surface_id = SurfaceId::mint("test:model:surface#spin").expect("identity");
        let mut ir = CadIr::empty();
        ir.geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
            directrix.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(10.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("a unit line"),
            )),
        ));
        ir.geometry
            .procedural_surfaces
            .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::AxisRevolution(
                cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::try_new(
                    directrix,
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("a unit axis"),
            ),
            None,
        ));
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Procedural {
                    construction,
                    cache: None,
                },
            ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let points = vec![Point3::new(0.0, 10.0, 2.0), Point3::new(-10.0, 0.0, 4.0)];
        let values = SupportUvLane::new(
            vec![
                [0.002, std::f64::consts::FRAC_PI_2],
                [0.004, std::f64::consts::PI],
            ],
            points.len(),
        )
        .expect("a lane");
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_SUPPORT_UV_LANE_GEOMETRY_WORK);
        assert!(support_uv_lane_matches_surface_with_budget(
            &index,
            &surface_id,
            &points,
            1.0e-9,
            Some(&values),
            &geometry_budget,
        )
        .expect("evaluation stays within session limits"));
    });
}

#[test]
fn support_uv_lane_slice_is_the_same_whatever_the_phase_holds() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let lane_work = super::SupportUvLaneWork::default();
    for phase_work in [
        MAX_SUPPORT_UV_LANE_GEOMETRY_WORK,
        MAX_SUPPORT_UV_LANE_GEOMETRY_WORK * 8,
    ] {
        let parent = GeometryWorkBudget::from_context(&ctx, phase_work);
        let lane = lane_work
            .admit(&parent)
            .expect("the phase holds a whole lane slice");
        assert!(lane.charge_by(MAX_SUPPORT_UV_LANE_GEOMETRY_WORK));
        assert!(!lane.charge());
    }
    let spent = GeometryWorkBudget::from_context(&ctx, MAX_SUPPORT_UV_LANE_GEOMETRY_WORK * 2);
    assert!(spent.charge_by(MAX_SUPPORT_UV_LANE_GEOMETRY_WORK + 1));
    assert!(lane_work.admit(&spent).is_none());
    assert!(spent.exhausted());
}

#[test]
fn a_chart_tolerance_pass_leaves_the_effective_tolerance_pass_its_reserve() {
    use super::{solve_pass_slice, EFFECTIVE_TOLERANCE_PASS_RESERVE_WORK};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let parent = GeometryWorkBudget::from_context(&ctx, MAX_SUPPORT_UV_LANE_GEOMETRY_WORK);
    let lane = super::SupportUvLaneWork::default()
        .admit(&parent)
        .expect("the phase holds a whole lane slice");
    let first = solve_pass_slice(&lane, 0, 2).expect("a chart-tolerance pass slice");
    while first.charge() {}
    assert!(first.exhausted());
    assert!(!lane.exhausted());
    assert_eq!(lane.remaining(), EFFECTIVE_TOLERANCE_PASS_RESERVE_WORK);
    assert!(solve_pass_slice(&lane, 1, 2).is_none());
    assert!(solve_pass_slice(&lane, 0, 1).is_none());
    assert!(lane.charge_by(EFFECTIVE_TOLERANCE_PASS_RESERVE_WORK));
    assert!(!lane.charge());
}

#[test]
fn unseeded_nurbs_completion_accepts_only_a_tolerance_certified_coarse_fit() {
    const FIT_TOLERANCE: f64 = 1.0e-10;
    const GEOMETRY_WORK: usize = 256;

    for work_limit in [GEOMETRY_WORK, 32768] {
        crate::test_support::with_decode_context(|geometry_ctx| {
            let surface_id = SurfaceId::mint("test:model:entity#synthetic:coarse-nurbs-support")
                .expect("identity grammar");
            let nurbs = cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .expect("valid test surface");
            let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs.clone()));
            let mut ir = CadIr::empty();
            ir.geometry
                .surfaces
                .push(cadmpeg_ir::geometry::Surface::new(
                    surface_id.clone(),
                    geometry.clone(),
                ));
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);

            let fit_budget = GeometryWorkBudget::from_context(geometry_ctx, work_limit);
            let parameters = unseeded_nurbs_surface_parameters_with_index_and_budget(
                &index,
                &surface_id,
                &geometry,
                &nurbs,
                Point3::new(0.5, 0.5, 0.0),
                FIT_TOLERANCE,
                &fit_budget,
            );
            if work_limit == GEOMETRY_WORK {
                assert_eq!(parameters, Ok(None));
                assert!(fit_budget.exhausted());
                assert!(geometry_ctx.resource_refusal().is_none());
                crate::test_support::with_decode_context(|miss_ctx| {
                    let miss_budget = GeometryWorkBudget::from_context(miss_ctx, work_limit);
                    let missed = unseeded_nurbs_surface_parameters_with_index_and_budget(
                        &index,
                        &surface_id,
                        &geometry,
                        &nurbs,
                        Point3::new(0.5, 0.5, 1.0),
                        FIT_TOLERANCE,
                        &miss_budget,
                    );
                    assert_eq!(missed, Ok(None));
                    assert!(miss_budget.exhausted());
                    assert!(miss_ctx.resource_refusal().is_none());
                });
                return;
            }
            let parameters = parameters
                .expect("evaluation stays within session limits")
                .expect("coarse grid contains the exact chart point");
            assert_eq!(parameters, Point2::new(0.5, 0.5));

            let miss_budget = GeometryWorkBudget::from_context(geometry_ctx, work_limit);
            assert!(unseeded_nurbs_surface_parameters_with_index_and_budget(
                &index,
                &surface_id,
                &geometry,
                &nurbs,
                Point3::new(0.5, 0.5, 1.0),
                FIT_TOLERANCE,
                &miss_budget,
            )
            .expect("evaluation stays within session limits")
            .is_none());
        });
    }
}

#[test]
fn empty_support_uv_phases_skip_at_local_geometry_work_limit() {
    crate::test_support::with_decode_context(|ctx| {
        let geometry_budget = GeometryWorkBudget::from_context(ctx, 0);
        assert!(!geometry_budget.charge());
        let support_budget = cadmpeg_core::decode::WorkBudget::new(100);
        let mut ir = CadIr::empty();
        super::complete_ext11_support_uv_with_budget(&mut ir, &[], &geometry_budget)
            .expect("an exhausted local slice skips serialized completion");
        super::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
            ctx,
            &mut ir,
            &[],
            &std::collections::BTreeSet::new(),
            &support_budget,
            &geometry_budget,
            None,
        )
        .expect("an exhausted local slice skips lane validation");
        assert!(ctx.resource_refusal().is_none());
    });
}

fn rail_on_offset_spine_blend(
    chordal_error: f64,
) -> (
    CadIr,
    cadmpeg_ir::ids::ProceduralCurveId,
    super::PendingExt11SupportUv,
) {
    use crate::test_support::intersection::blend_on_offset_spine;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        legacy_cache::LegacyCache, procedural_curves::ProceduralCurveDefinition, Curve,
        CurveGeometry, ProceduralCurve, SolvedCurveGeometry,
    };
    let (mut ir, spine) = blend_on_offset_spine(false);
    let blend = SurfaceId::mint("test:model:blend-surf#1").expect("identity grammar");
    let surface = |id: &SurfaceId| {
        ir.geometry
            .surfaces
            .iter()
            .find(|surface| &surface.id == id)
            .expect("a surface")
            .geometry
            .clone()
    };
    let support = {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        super::super::blend::blend_surface_definition_with_index(&index, &blend)
            .expect("a circular blend")
            .supports[0]
            .clone()
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface(&support) else {
        panic!("a cube plane")
    };
    let Some(SolvedCurveGeometry::Nurbs(spine_chart)) = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == spine)
        .expect("the spine")
        .geometry
        .solved_cache()
        .cloned()
    else {
        panic!("a spine chart")
    };
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    let rail: Vec<Point3> = spine_chart
        .pole_rows()
        .raw_points()
        .into_iter()
        .map(|centre| {
            let height = (centre.x - origin.x) * normal.x
                + (centre.y - origin.y) * normal.y
                + (centre.z - origin.z) * normal.z;
            Point3::new(
                centre.x - height * normal.x,
                centre.y - height * normal.y,
                centre.z - height * normal.z,
            )
        })
        .collect();
    let knots = spine_chart.knots().as_slice().to_vec();
    let parameters = knots[1..knots.len() - 1].to_vec();
    let curve = cadmpeg_ir::ids::CurveId::mint("test:model:rail#0").expect("identity grammar");
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:intersection#rail")
        .expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(1, knots.clone(), rail.clone(), None, false)
                .expect("a rail chart"),
        )),
    ));
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [support, blend].map(|surface| IntcurveSupportSide {
                            surface: Some(surface),
                            ..IntcurveSupportSide::new()
                        }),
                        [knots[0], knots[knots.len() - 1]],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .expect("a support context"),
                    asm: None,
                    cache: Some(LegacyCache::try_new(chordal_error).expect("a fit tolerance")),
                },
            ),
        )
        .expect("a rail construction");
    let pending = (
        construction.clone(),
        super::ChartSamples::from_test_values(rail, parameters).expect("chart samples"),
        chordal_error,
        super::SerializedSupportUv::from_values([None, None]),
    );
    (ir, construction, pending)
}

#[test]
fn a_coupled_blend_lane_admits_the_tolerance_of_its_spine_cache() {
    use crate::test_support::intersection::OFFSET_SPINE_FIT_TOLERANCE;
    const CHORDAL_ERROR: f64 = 1.0e-3;
    let (mut ir, construction, pending) = rail_on_offset_spine_blend(CHORDAL_ERROR);
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = WorkBudget::new(1 << 16);
        let geometry_budget = GeometryWorkBudget::from_context(ctx, 1 << 24);
        let ledger = super::CompletionLedger::default();
        super::complete_coupled_support_uv(
            false,
            &mut ir,
            std::slice::from_ref(&pending),
            (
                &support_budget,
                &geometry_budget,
                super::SupportUvLaneWork::default(),
            ),
            cadmpeg_core::parallelism(),
            &mut BTreeMap::new(),
            (&mut BTreeMap::new(), &ledger),
        )
        .expect("the coupled wave stays within session limits");
        let procedural = ir
            .geometry
            .procedural_curves
            .iter()
            .find(|procedural| procedural.id == construction)
            .expect("the rail construction");
        assert!((0..2).all(|side| ledger.chart_completed(&construction, side)));
        let effective = ledger
            .effective(procedural)
            .expect("an effective tolerance")
            .get();
        assert!((effective - (CHORDAL_ERROR + OFFSET_SPINE_FIT_TOLERANCE)).abs() <= 1.0e-12);
    });
}

#[test]
fn ext11_blend_lane_admits_the_tolerance_of_its_spine_cache() {
    use crate::xt::carrier::intersection::SupportUvLane;
    crate::test_support::with_decode_context(|ctx| {
        let rail = LooseStoredRail::new(ctx);
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(&rail.ir);
        let blend = SurfaceId::mint("test:model:blend-surf#1").expect("identity grammar");
        let plane = model_index
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id != blend)
            .expect("plane support")
            .id
            .clone();
        let points = rail.pending.1.points();
        let lane = SupportUvLane::from_checked(
            rail.stored
                .iter()
                .map(|row| cadmpeg_ir::scalar::FiniteVector::new([row.u, row.v]).unwrap())
                .collect(),
            points.len(),
        )
        .unwrap();
        let budget = GeometryWorkBudget::from_context(ctx, 1 << 24);
        let assigned = super::assign_ext11_support_uv_to_surfaces_with_index(
            &model_index,
            [&blend, &plane],
            &points,
            LooseStoredRail::CHORDAL_ERROR,
            &[Some(lane), None],
            &budget,
        )
        .unwrap()
        .expect("ext11 lane within chordal error plus spine fit should be admitted");
        assert!(assigned[0].is_some());
    });
}

/// The control rows of the two support pcurves of `construction`.
fn support_lanes(
    ir: &CadIr,
    construction: &cadmpeg_ir::ids::ProceduralCurveId,
) -> [Option<Vec<Point2>>; 2] {
    let procedural = ir
        .geometry
        .procedural_curves
        .iter()
        .find(|procedural| &procedural.id == construction)
        .expect("the construction");
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
        context,
        ..
    } = procedural.definition()
    else {
        panic!("an intersection")
    };
    context.sides().each_ref().map(|side| {
        side.pcurve.as_ref().map(|pcurve| {
            let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry
            else {
                panic!("a polyline lane")
            };
            nurbs
                .control_points()
                .iter()
                .map(|point| point.get())
                .collect()
        })
    })
}

/// The rail of [`rail_on_offset_spine_blend`] with a stored blend-side lane
/// that lies farther from the chart than its chordal error and nearer than
/// the cache tolerance of the blend spine, plus the largest distance between a
/// blend-side lane and the chart.
struct LooseStoredRail<'a> {
    ir: CadIr,
    construction: cadmpeg_ir::ids::ProceduralCurveId,
    pending: super::PendingExt11SupportUv,
    stored: Vec<Point2>,
    ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
}

impl<'a> LooseStoredRail<'a> {
    const CHORDAL_ERROR: f64 = 1.0e-3;

    fn new(ctx: &'a cadmpeg_core::decode::DecodeContext<'a>) -> Self {
        let (mut ir, construction, mut pending) = rail_on_offset_spine_blend(Self::CHORDAL_ERROR);
        let mut solved = ir.clone();
        complete(ctx, &mut solved, &pending, 1 << 16);
        let [Some(plane), Some(blend)] = support_lanes(&solved, &construction) else {
            panic!("both lanes of the rail solve")
        };
        let stored: Vec<Point2> = blend
            .iter()
            .map(|row| Point2::new(row.u, (row.v - 0.05).abs()))
            .collect();
        let context = ir
            .geometry
            .procedural_curves
            .iter_mut()
            .find(|procedural| procedural.id == construction)
            .and_then(|procedural| procedural.intersection_context_mut())
            .expect("the rail context");
        for (side, lane) in [&plane, &stored].into_iter().enumerate() {
            context.set_unmapped_pcurve(
                side,
                Some(
                    super::linear_pcurve_geometry(&pending.1.parameters(), lane, [None, None])
                        .expect("a stored lane"),
                ),
            );
        }
        pending.3 = super::SerializedSupportUv::from_values([
            None,
            Some(stored.iter().map(|row| [row.u, row.v]).collect()),
        ]);
        let rail = Self {
            ir,
            construction,
            pending,
            stored,
            ctx,
        };
        let departure = rail.departure(&rail.stored);
        assert!(
            departure > 10.0 * Self::CHORDAL_ERROR
                && departure < crate::test_support::intersection::OFFSET_SPINE_FIT_TOLERANCE,
            "{departure}"
        );
        rail
    }

    fn departure(&self, lane: &[Point2]) -> f64 {
        let blend = SurfaceId::mint("test:model:blend-surf#1").expect("identity grammar");
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&self.ir);
        let geometry = &index
            .surfaces(blend.as_str(), cadmpeg_ir::index::StandardIndex)
            .expect("the blend")
            .geometry;
        let budget = GeometryWorkBudget::from_context(self.ctx, 1 << 24);
        let points = self.pending.1.points();
        assert_eq!(lane.len(), points.len());
        lane.iter()
            .zip(&points)
            .map(|(row, point)| {
                let on_blend = super::super::blend::decoded_surface_point_with_geometry_and_budget(
                    &index, &blend, geometry, row.u, row.v, 0, &budget,
                )
                .expect("the query stays within session limits")
                .expect("a point of the blend");
                Point3::distance(on_blend, *point)
            })
            .fold(0.0, f64::max)
    }

    /// Moves the chart so far that no lane reproduces it within its chordal
    /// error.
    fn move_chart_off_the_blend(&mut self) {
        self.move_chart_by(0.02);
    }

    fn move_chart_by(&mut self, off: f64) {
        let mut points = self.pending.1.points();
        let parameters = self.pending.1.parameters();
        for point in &mut points {
            point.x += off;
            point.y += off;
            point.z += off;
        }
        self.pending.1 =
            super::ChartSamples::from_test_values(points, parameters).expect("chart samples");
    }

    fn raised(&self, ledger: &super::CompletionLedger) -> bool {
        ledger.raised().contains_key(&self.construction)
    }

    fn completed_lane(&mut self, support_samples: usize) -> Vec<Point2> {
        complete(self.ctx, &mut self.ir, &self.pending, support_samples);
        let [_, Some(lane)] = support_lanes(&self.ir, &self.construction) else {
            panic!("the rail keeps a blend-side lane")
        };
        lane
    }
}

fn complete(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &super::PendingExt11SupportUv,
    support_samples: usize,
) {
    complete_within(ctx, ir, pending, (support_samples, 1 << 24));
}

/// Completes the lanes within `support_samples` and `geometry_work`. Returns
/// the geometry work that this took and the ledger.
fn complete_within(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &super::PendingExt11SupportUv,
    (support_samples, geometry_work): (usize, usize),
) -> (usize, super::CompletionLedger) {
    let support_budget = WorkBudget::new(support_samples);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, geometry_work);
    let ledger = super::CompletionLedger::default();
    complete_support_uv_with_budget_and_endpoint_witnesses(
        ir,
        std::slice::from_ref(pending),
        (&support_budget, &geometry_budget),
        (&support_budget, &geometry_budget),
        super::SupportUvCompletionScope {
            raises: &ledger,
            endpoint_witnesses: &mut BTreeMap::new(),
            lane_work: super::SupportUvLaneWork::default(),
            workers: 1,
        },
    )
    .expect("completion stays within session limits");
    (geometry_budget.consumed(), ledger)
}

#[test]
fn a_solved_lane_replaces_a_stored_lane_that_misses_the_chart() {
    crate::test_support::with_decode_context(|ctx| {
        let mut rail = LooseStoredRail::new(ctx);
        let lane = rail.completed_lane(1 << 16);
        let departure = rail.departure(&lane);
        assert!(departure <= LooseStoredRail::CHORDAL_ERROR, "{departure}");
    });
}

#[test]
fn an_open_side_solves_before_it_takes_a_stored_lane_that_misses_the_chart() {
    crate::test_support::with_decode_context(|ctx| {
        let mut rail = LooseStoredRail::new(ctx);
        rail.ir
            .geometry
            .procedural_curves
            .iter_mut()
            .find(|procedural| procedural.id == rail.construction)
            .and_then(|procedural| procedural.intersection_context_mut())
            .expect("the rail context")
            .set_unmapped_pcurve(1, None);
        let lane = rail.completed_lane(1 << 16);
        let departure = rail.departure(&lane);
        assert!(departure <= LooseStoredRail::CHORDAL_ERROR, "{departure}");
    });
}

#[test]
fn a_stored_lane_stays_when_the_solved_lane_misses_the_chart_too() {
    crate::test_support::with_decode_context(|ctx| {
        let mut rail = LooseStoredRail::new(ctx);
        rail.move_chart_off_the_blend();
        let stated = rail.departure(&rail.stored);
        assert!(stated < crate::test_support::intersection::OFFSET_SPINE_FIT_TOLERANCE);
        let lane = rail.completed_lane(1 << 16);
        assert_eq!(lane, rail.stored);
    });
}

/// The chart lies off the blend and states a chordal error that the solved
/// lane meets and the stored lane just misses.
#[test]
fn a_stored_lane_stays_when_the_solved_lane_is_only_a_little_nearer() {
    crate::test_support::with_decode_context(|ctx| {
        for serialized in [true, false] {
            let mut rail = LooseStoredRail::new(ctx);
            rail.move_chart_by(0.1);
            let stored = rail.departure(&rail.stored);
            rail.pending.2 = 0.95 * stored;
            if !serialized {
                rail.pending.3 = super::SerializedSupportUv::from_values([None, None]);
            }
            let solved = {
                let mut open = LooseStoredRail::new(ctx);
                open.move_chart_by(0.1);
                open.pending.2 = rail.pending.2;
                open.pending.3 = super::SerializedSupportUv::from_values([None, None]);
                open.ir
                    .geometry
                    .procedural_curves
                    .iter_mut()
                    .find(|procedural| procedural.id == open.construction)
                    .and_then(|procedural| procedural.intersection_context_mut())
                    .expect("the rail context")
                    .set_unmapped_pcurve(1, None);
                let lane = open.completed_lane(1 << 16);
                open.departure(&lane)
            };
            assert!(
                solved < rail.pending.2 && 2.0 * solved > stored,
                "{solved} {stored}"
            );
            let lane = rail.completed_lane(1 << 16);
            assert_eq!(lane, rail.stored, "{serialized}: {solved} {stored}");
        }
    });
}

/// Both solved rows are on the chart. Between them the lane goes once round the
/// cylinder, or leaves the chord of the chart by more than half of what the
/// stored lane misses.
#[test]
fn a_solved_lane_that_leaves_the_chart_between_its_rows_is_not_nearer() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::math::Vector3;
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("a cylinder"),
    ));
    let mut ir = CadIr::empty();
    let id = SurfaceId::mint("test:model:surf#cylinder").expect("identity grammar");
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            id.clone(),
            cylinder.clone(),
        ));
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    crate::test_support::with_decode_context(|ctx| {
        let budget = GeometryWorkBudget::from_context(ctx, 1 << 20);
        let turn = std::f64::consts::TAU;
        for (end, lane_end, nearer) in [
            (0.0, 0.0, true),
            (0.0, turn, false),
            (0.1, 0.1, true),
            (0.22, 0.22, false),
        ] {
            let chart = [
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(f64::cos(end), f64::sin(end), 1.0),
            ];
            let stored = [Point2::new(0.01, 0.0), Point2::new(end + 0.01, 1.0)];
            let solved = [Point2::new(0.0, 0.0), Point2::new(lane_end, 1.0)];
            let answer = super::solved_lane_is_nearer(
                &index,
                (&id, &cylinder),
                &chart,
                (&solved, &stored),
                1.0e-3,
                &budget,
            )
            .expect("the lanes stay within session limits");
            assert_eq!(answer, nearer, "{end} {lane_end}");
        }
    });
}

/// The chart lies past an end of the section, or within it.
#[test]
fn a_solved_lane_that_leaves_the_section_of_a_blend_is_not_nearer() {
    crate::test_support::with_decode_context(|ctx| {
        let rail = LooseStoredRail::new(ctx);
        let blend = SurfaceId::mint("test:model:blend-surf#1").expect("identity grammar");
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&rail.ir);
        let geometry = &index
            .surfaces(blend.as_str(), cadmpeg_ir::index::StandardIndex)
            .expect("the blend")
            .geometry;
        let budget = GeometryWorkBudget::from_context(ctx, 1 << 24);
        for (v, nearer) in [(0.01, true), (-0.01, false), (1.01, false)] {
            let lane = |v: f64| rail.stored.iter().map(move |row| Point2::new(row.u, v));
            let solved: Vec<_> = lane(v).collect();
            let stored: Vec<_> = lane(v.clamp(0.0, 1.0).round()).collect();
            let chart: Vec<_> = solved
                .iter()
                .map(|row| {
                    super::super::blend::decoded_surface_point_with_geometry_and_budget(
                        &index, &blend, geometry, row.u, row.v, 0, &budget,
                    )
                    .expect("the query stays within session limits")
                    .expect("a point of the blend")
                })
                .collect();
            let answer = super::solved_lane_is_nearer(
                &index,
                (&blend, geometry),
                &chart,
                (&solved, &stored),
                1.0e-2,
                &budget,
            )
            .expect("the lanes stay within session limits");
            assert_eq!(answer, nearer, "{v}");
        }
    });
}

#[test]
fn a_stored_lane_that_misses_the_chart_stays_when_no_lane_solves() {
    crate::test_support::with_decode_context(|ctx| {
        let mut rail = LooseStoredRail::new(ctx);
        let lane = rail.completed_lane(0);
        assert_eq!(lane, rail.stored);
    });
}

#[test]
fn a_stored_lane_stays_when_the_work_ends_before_the_solved_lane_is_checked() {
    crate::test_support::with_decode_context(|ctx| {
        let mut rail = LooseStoredRail::new(ctx);
        rail.move_chart_off_the_blend();
        rail.pending.3 = super::SerializedSupportUv::from_values([None, None]);
        let (whole, _) =
            complete_within(ctx, &mut rail.ir.clone(), &rail.pending, (1 << 16, 1 << 24));
        for short in [0, 1, whole / 64, whole / 16, whole / 4, whole / 2, whole] {
            let mut ir = rail.ir.clone();
            let (_, ledger) =
                complete_within(ctx, &mut ir, &rail.pending, (1 << 16, whole - short));
            let [_, Some(lane)] = support_lanes(&ir, &rail.construction) else {
                panic!("the rail keeps a blend-side lane")
            };
            assert_eq!(lane, rail.stored, "{short} of {whole} missing");
            assert!(rail.raised(&ledger), "{short} of {whole} missing");
        }
    });
}

#[test]
fn a_stored_lane_that_misses_the_chart_raises_the_tolerance_without_a_solve() {
    crate::test_support::with_decode_context(|ctx| {
        let mut rail = LooseStoredRail::new(ctx);
        let (_, ledger) = complete_within(ctx, &mut rail.ir, &rail.pending, (0, 1 << 24));
        assert!(rail.raised(&ledger));
    });
}

fn lane_off_by_linear_precision() -> (
    CadIr,
    cadmpeg_ir::ids::ProceduralCurveId,
    super::PendingExt11SupportUv,
) {
    use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    const CHORDAL_ERROR: f64 = 1.0e-14;
    let mut ir = crate::test_support::intersection::intersection_cube(1.0, CHORDAL_ERROR)
        .expect("the intersection fixture");
    let construction = ir.geometry.procedural_curves[0].id.clone();
    let curve = ir.geometry.edges[0]
        .carrier
        .curve()
        .expect("an edge curve")
        .clone();
    let Some(SolvedCurveGeometry::Nurbs(cache)) = ir
        .geometry
        .curves
        .iter()
        .find(|carrier| carrier.id == curve)
        .and_then(|carrier| carrier.geometry.solved_cache())
        .cloned()
    else {
        panic!("a NURBS chart cache")
    };
    let first = ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection")
        .sides()[0]
        .surface
        .clone()
        .expect("a support");
    let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == first)
        .map(|surface| surface.geometry.clone())
    else {
        panic!("a cube plane")
    };
    let normal = *plane.frame().axis().as_raw();
    let off = 0.1 * LINEAR_RESOLUTION_MM;
    let mut points = cache.pole_rows().raw_points();
    points[1] = Point3::new(
        points[1].x + off * normal.x,
        points[1].y + off * normal.y,
        points[1].z + off * normal.z,
    );
    let knots = cache.knots().as_slice().to_vec();
    let pending = (
        construction.clone(),
        super::ChartSamples::from_test_values(points, knots[1..knots.len() - 1].to_vec())
            .expect("chart samples"),
        CHORDAL_ERROR,
        super::SerializedSupportUv::from_values([None, None]),
    );
    (ir, construction, pending)
}

#[test]
fn a_lane_reproduces_its_chart_within_the_modeller_linear_precision() {
    let (mut ir, construction, pending) = lane_off_by_linear_precision();
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = WorkBudget::new(1 << 16);
        let geometry_budget = GeometryWorkBudget::from_context(ctx, 1 << 24);
        let ledger = super::CompletionLedger::default();
        complete_support_uv_with_budget_and_endpoint_witnesses(
            &mut ir,
            std::slice::from_ref(&pending),
            (&support_budget, &geometry_budget),
            (&support_budget, &geometry_budget),
            super::SupportUvCompletionScope {
                raises: &ledger,
                endpoint_witnesses: &mut BTreeMap::new(),
                lane_work: crate::xt::carrier::support_uv::SupportUvLaneWork::default(),
                workers: cadmpeg_core::parallelism(),
            },
        )
        .expect("completion stays within session limits");
        assert!((0..2).all(|side| ledger.chart_completed(&construction, side)));
    });
}

#[test]
fn invalidation_keeps_a_lane_within_modeller_linear_precision() {
    let (mut ir, construction, pending) = lane_off_by_linear_precision();
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = WorkBudget::new(1 << 16);
        let geometry_budget = GeometryWorkBudget::from_context(ctx, 1 << 24);
        let ledger = super::CompletionLedger::default();
        complete_support_uv_with_budget_and_endpoint_witnesses(
            &mut ir,
            std::slice::from_ref(&pending),
            (&support_budget, &geometry_budget),
            (&support_budget, &geometry_budget),
            super::SupportUvCompletionScope {
                raises: &ledger,
                endpoint_witnesses: &mut BTreeMap::new(),
                lane_work: crate::xt::carrier::support_uv::SupportUvLaneWork::default(),
                workers: cadmpeg_core::parallelism(),
            },
        )
        .expect("completion stays within session limits");
        assert!((0..2).all(|side| ledger.chart_completed(&construction, side)));

        super::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
            ctx,
            &mut ir,
            std::slice::from_ref(&pending),
            &BTreeSet::new(),
            &support_budget,
            &geometry_budget,
            None,
        )
        .expect("invalidation stays within session limits");
        let context = ir.geometry.procedural_curves[0]
            .intersection_context_mut()
            .expect("an intersection");
        assert!(
            context.sides()[0].pcurve.is_some(),
            "side 0 lane within LINEAR_RESOLUTION_MM must not be stripped"
        );
    });
}

#[test]
fn a_chart_sample_is_off_edge_outside_every_edge_interval_and_vertex() {
    use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, Point, Vertex};

    let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
    let mut ir = CadIr::empty();
    let vertices = [
        VertexId::mint("test:model:entity#synthetic:vertex-0").expect("identity grammar"),
        VertexId::mint("test:model:entity#synthetic:vertex-1").expect("identity grammar"),
    ];
    for (index, x) in [1.0, 3.0].into_iter().enumerate() {
        let point = PointId::mint(format!("test:model:entity#synthetic:point-{index}"))
            .expect("identity grammar");
        ir.geometry.points.push(Point::new(
            point.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ));
        ir.geometry
            .vertices
            .push(Vertex::new(vertices[index].clone(), point));
    }
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            vertices[0].clone(),
            vertices[1].clone(),
        )),
        ..Edge::new(
            EdgeId::mint("test:model:entity#synthetic:edge").expect("identity grammar"),
            EdgeCarrier::new(Some(curve.clone()), Some([1.0, 3.0])).unwrap(),
        )
    });
    let parameters = [0.0, 1.0, 2.0, 3.0 + 1.0e-12, 4.0];
    let points = parameters.map(|parameter| Point3::new(parameter, 0.0, 0.0));
    let off_edge = |ir: &CadIr| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        super::chart_samples_off_edges(
            &index,
            ir,
            &curve,
            (&parameters, &points),
            0.1,
            &super::super::pcurves::edge_indices_by_curve(ir),
        )
        .expect("the query charges no session limit")
    };
    assert_eq!(off_edge(&ir), [true, false, false, false, true]);

    ir.geometry.edges[0].set_param_range(None);
    assert_eq!(off_edge(&ir), [false; 5]);

    ir.geometry.edges.clear();
    assert_eq!(off_edge(&ir), [false; 5]);
}

#[test]
fn parallel_invalidate_and_complete_ext11_match_serial() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};

    let surface_id = SurfaceId::mint("test:model:entity#synthetic:par-uv-surface").unwrap();
    let mut base_ir = CadIr::empty();
    base_ir
        .geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                            vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .unwrap(),
            )),
        ));

    let valid_pcurve = super::linear_pcurve_geometry(
        &[0.0, 1.0],
        &[Point2::new(0.2, 0.3), Point2::new(0.7, 0.8)],
        [None, None],
    )
    .unwrap();
    let bad_pcurve = super::linear_pcurve_geometry(
        &[0.0, 1.0],
        &[Point2::new(0.9, 0.9), Point2::new(0.1, 0.1)],
        [None, None],
    )
    .unwrap();

    let mut pending_invalidate = Vec::new();
    let mut pending_ext11 = Vec::new();
    for i in 0..8_usize {
        let proc_id = ProceduralCurveId::mint(format!("test:model:curve#par-inv-{i}")).unwrap();
        let curve_id = CurveId::mint(format!("test:model:curve#owner-inv-{i}")).unwrap();
        let pcurve = if i % 3 == 0 {
            bad_pcurve.clone()
        } else {
            valid_pcurve.clone()
        };
        let support_pcurve =
            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::new(pcurve, None);
        base_ir
            .geometry
            .procedural_curves
            .push(ProceduralCurve::new(
                proc_id.clone(),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(surface_id.clone()),
                                pcurve: Some(support_pcurve),
                                ..IntcurveSupportSide::new()
                            },
                            IntcurveSupportSide::new(),
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                    asm: None,
                    cache: None,
                },
            ));
        base_ir.geometry.curves.push(Curve::new(
            curve_id,
            CurveGeometry::Procedural {
                construction: proc_id.clone(),
                cache: Some(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(2.0, 3.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            },
        ));
        pending_invalidate.push((
            proc_id,
            super::ChartSamples::from_test_values(
                vec![Point3::new(2.0, 3.0, 0.0), Point3::new(7.0, 3.0, 0.0)],
                vec![0.0, 1.0],
            )
            .unwrap(),
            1.0e-6,
            super::SerializedSupportUv::default(),
        ));

        let ext_proc_id = ProceduralCurveId::mint(format!("test:model:curve#par-ext-{i}")).unwrap();
        let ext_curve_id = CurveId::mint(format!("test:model:curve#owner-ext-{i}")).unwrap();
        base_ir
            .geometry
            .procedural_curves
            .push(ProceduralCurve::new(
                ext_proc_id.clone(),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(surface_id.clone()),
                                ..IntcurveSupportSide::new()
                            },
                            IntcurveSupportSide {
                                surface: Some(surface_id.clone()),
                                ..IntcurveSupportSide::new()
                            },
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                    asm: None,
                    cache: None,
                },
            ));
        base_ir.geometry.curves.push(Curve::new(
            ext_curve_id,
            CurveGeometry::Procedural {
                construction: ext_proc_id.clone(),
                cache: None,
            },
        ));
        pending_ext11.push((
            ext_proc_id,
            super::ChartSamples::from_test_values(
                vec![Point3::new(2.0, 3.0, 0.0), Point3::new(7.0, 8.0, 0.0)],
                vec![0.0, 1.0],
            )
            .unwrap(),
            1.0e-6,
            super::SerializedSupportUv::from_ext11([
                Some(vec![[0.0002, 0.0003], [0.0007, 0.0008]]),
                Some(vec![[0.0002, 0.0003], [0.0007, 0.0008]]),
            ]),
        ));
    }

    crate::test_support::with_decode_context(|ctx| {
        let mut ir_par = base_ir.clone();
        let support_par = WorkBudget::new(1_000);
        let geom_par = GeometryWorkBudget::from_context(ctx, 100_000);
        let res_par = super::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
            ctx,
            &mut ir_par,
            &pending_invalidate,
            &BTreeSet::new(),
            &support_par,
            &geom_par,
            Some(super::SupportUvLaneWork::default()),
        )
        .unwrap();
        super::complete_ext11_support_uv_with_budget(&mut ir_par, &pending_ext11, &geom_par)
            .unwrap();

        let mut ir_ser = base_ir;
        let support_ser = WorkBudget::new(1_000);
        let geom_ser = GeometryWorkBudget::from_context(ctx, 100_000);
        let mut ser_witnesses: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for item in &pending_invalidate {
            let single = super::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
                ctx,
                &mut ir_ser,
                std::slice::from_ref(item),
                &BTreeSet::new(),
                &support_ser,
                &geom_ser,
                Some(super::SupportUvLaneWork::default()),
            )
            .unwrap();
            for (k, mut v) in single.endpoint_witnesses {
                ser_witnesses.entry(k).or_default().append(&mut v);
            }
        }
        for item in &pending_ext11 {
            super::complete_ext11_support_uv_with_budget(
                &mut ir_ser,
                std::slice::from_ref(item),
                &geom_ser,
            )
            .unwrap();
        }
        assert_eq!(res_par.endpoint_witnesses, ser_witnesses);
        assert_eq!(support_par.consumed(), support_ser.consumed());
        assert_eq!(geom_par.consumed(), geom_ser.consumed());
        assert_eq!(
            cadmpeg_core::serde_erase::json::to_value(&ir_par).unwrap(),
            cadmpeg_core::serde_erase::json::to_value(&ir_ser).unwrap(),
        );
    });
}

#[test]
fn nurbs_continuation_seed_refines_past_loose_chordal_tolerance() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};

    let surface_id = SurfaceId::mint("test:model:surface#1").unwrap();
    let other_id = SurfaceId::mint("test:model:surface#2").unwrap();
    let curve_id = CurveId::mint("test:model:curve#1").unwrap();
    let proc_id = ProceduralCurveId::mint("test:model:intersection#1").unwrap();
    let nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    let mut ir = CadIr::empty();
    for (id, surface) in [
        (surface_id.clone(), nurbs.clone()),
        (other_id.clone(), nurbs),
    ] {
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                id,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            ));
    }
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        proc_id.clone(),
        ProceduralCurveDefinition::Intersection {
            context: IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: Some(surface_id),
                        ..IntcurveSupportSide::new()
                    },
                    IntcurveSupportSide {
                        surface: Some(other_id),
                        ..IntcurveSupportSide::new()
                    },
                ],
                [0.0, 0.1],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap(),
            asm: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve::new(
        curve_id,
        CurveGeometry::Procedural {
            construction: proc_id.clone(),
            cache: None,
        },
    ));
    let points = vec![
        Point3::new(0.2, 0.3, 0.0),
        Point3::new(0.25, 0.3, 0.0),
        Point3::new(0.3, 0.3, 0.0),
    ];
    let pending = vec![(
        proc_id,
        super::ChartSamples::from_test_values(points.clone(), vec![0.0, 0.05, 0.1]).unwrap(),
        0.1,
        super::SerializedSupportUv::from_ext11([None, None]),
    )];
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = WorkBudget::new(1_000);
        let budget = GeometryWorkBudget::from_context(ctx, 100_000);
        let ledger = super::CompletionLedger::default();
        complete_support_uv_with_budget_and_endpoint_witnesses(
            &mut ir,
            &pending,
            (&support_budget, &budget),
            (&support_budget, &budget),
            super::SupportUvCompletionScope {
                raises: &ledger,
                endpoint_witnesses: &mut BTreeMap::new(),
                lane_work: super::SupportUvLaneWork::default(),
                workers: 1,
            },
        )
        .unwrap();
        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("expected intersection context");
        };
        let PcurveGeometry::Nurbs { nurbs: pcurve } =
            &context.sides()[0].pcurve.as_ref().expect("pcurve").geometry
        else {
            panic!("expected NURBS pcurve");
        };
        let poles = pcurve.control_points();
        assert_eq!(poles.len(), 3);
        for (pole, expected) in poles.iter().zip(points.iter()) {
            let p = pole.get();
            assert!(
                (p.u - expected.x).abs() <= 1.0e-5,
                "u={p:?} vs {expected:?}"
            );
            assert!(
                (p.v - expected.y).abs() <= 1.0e-5,
                "v={p:?} vs {expected:?}"
            );
        }
    });
}

mod completed_departure;
mod equivalence;
mod lane_work;
mod ordered_attempts;

/// The rounding of a sine whose angle lies `1e12` out.
const EPS_ANGLE: f64 = 1.0e-12;

/// A certified lane is compared with its chart at its ends alone. One with a
/// stray angle is compared at each of its samples.
#[test]
fn a_solved_lane_with_a_stray_angle_is_compared_with_its_whole_chart() {
    use super::{solved_lane_solution, LaneSolution, LaneTask, SerializedSupportUv, SolvedLane};
    use crate::xt::carrier::intersection::chart_samples::ChartSamples;
    use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide;
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
    use cadmpeg_ir::math::Vector3;

    let mut ir = CadIr::empty();
    let id = SurfaceId::mint("test:model:surf#cylinder").expect("identity grammar");
    let cylinder = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("a cylinder");
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
        ));
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let angles = [0.0_f64, 0.5, 1.0];
    let chart = angles.map(|angle| Point3::new(angle.cos(), angle.sin(), 0.0));
    let samples = ChartSamples::from_test_values(chart.to_vec(), angles.to_vec()).expect("chart");
    let task = LaneTask {
        procedural_id: &ProceduralCurveId::mint("test:model:procedural#lane").expect("identity"),
        samples: &samples,
        fit_tolerance: 1.0e-3,
        serialized: &SerializedSupportUv::default(),
        side: 0,
        owner: &CurveId::mint("test:model:curve#lane").expect("identity"),
        sides: &[
            IntcurveSupportSide {
                surface: Some(id.clone()),
                ..IntcurveSupportSide::new()
            },
            IntcurveSupportSide::new(),
        ],
        surface_id: &id,
        surface: &ir.geometry.surfaces[0],
        source_pcurve: None,
        spine_lanes: 0,
    };
    crate::test_support::with_decode_context(|ctx| {
        let budget = GeometryWorkBudget::from_context(ctx, 1 << 20);
        let stray = 4096.0 * std::f64::consts::TAU;
        for (first, middle, solved) in [
            (0.0, 0.5, true),
            (0.0, 0.9, true),
            (stray, 0.5, true),
            (stray, 0.9, false),
        ] {
            let lane = SolvedLane {
                uv: [first, middle, 1.0].map(|u| Point2::new(u, 0.0)).to_vec(),
                certified: true,
                off_edge_boundaries: Vec::new(),
            };
            let solution = solved_lane_solution(&index, &task, lane, 1.0e-3, &budget)
                .expect("the lane is inside the budget");
            assert_eq!(
                matches!(solution, LaneSolution::Solved { .. }),
                solved,
                "first {first}, middle {middle}"
            );
        }
    });
}

#[test]
fn a_stray_angle_of_a_solved_lane_comes_back_to_the_same_point() {
    use std::f64::consts::TAU;

    let far = 1e12_f64;
    let mut lane = [Point2::new(far, 4.5), Point2::new(far + 0.25, 4.75)];
    assert!(super::return_stray_samples([Some(TAU), None], &mut lane));
    for (sample, angle) in lane.iter().zip([far, far + 0.25]) {
        assert!(sample.u.abs() <= std::f64::consts::PI);
        assert!((sample.u.sin() - angle.sin()).abs() < EPS_ANGLE);
        assert!((sample.u.cos() - angle.cos()).abs() < EPS_ANGLE);
    }
    assert_eq!([lane[0].v, lane[1].v], [4.5, 4.75]);

    let mut lane = [Point2::new(0.5, 3.0 * 4096.0 + 1.0)];
    assert!(super::return_stray_samples([None, Some(3.0)], &mut lane));
    assert_eq!(lane, [Point2::new(0.5, 1.0)]);
}

#[test]
fn a_lane_within_the_period_limit_keeps_its_turns() {
    use std::f64::consts::TAU;

    let stated = [
        Point2::new(3.0 * TAU, -7.0),
        Point2::new(1000.0 * TAU, 1e12),
        Point2::new(f64::NEG_INFINITY, 0.0),
    ];
    let mut lane = stated;
    assert!(!super::return_stray_samples([Some(TAU), None], &mut lane));
    assert_eq!(lane, stated);
}

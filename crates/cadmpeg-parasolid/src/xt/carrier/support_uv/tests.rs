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
fn serialized_support_seed_selection_converts_planar_lanes() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::math::Vector3;

    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        )
        .expect("plane"),
    ));
    let source =
        super::SerializedSupportUv::from_values([Some(vec![[1., 2.]]), Some(vec![[3., 4.]])]);
    let empty = CadIr::empty();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&empty);
    assert_eq!(
        super::serialized_support_uv_seed_candidates(&index, &surface, &source, 0, 0),
        [
            Some(Point2::new(1000., 2000.)),
            Some(Point2::new(3000., 4000.)),
            None,
            None
        ]
    );
    assert_eq!(
        super::serialized_support_uv_seed_for_side(&index, &surface, &source, 0),
        Some(Point2::new(1000., 2000.))
    );
}

#[test]
fn distinct_chart_endpoints_reject_constant_uv_even_with_loose_fit() {
    crate::test_support::with_decode_context(|ctx| {
        let surface = SurfaceId::mint("test:model:entity#synthetic:cached-plane").unwrap();
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0., 0., 0.),
                    cadmpeg_ir::math::Vector3::new(0., 0., 1.),
                    cadmpeg_ir::math::Vector3::new(1., 0., 0.),
                )
                .unwrap(),
            )),
            source_object: None,
        });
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
fn linear_knots_repeat_end_parameters() {
    assert_eq!(super::linear_knots(&[0.0, 1.0]), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn support_uv_completion_skips_at_local_geometry_work_limit() {
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = cadmpeg_core::decode::WorkBudget::new(10);
        let geometry_budget = GeometryWorkBudget::from_context(ctx, 0);
        assert!(!geometry_budget.charge());
        assert!(geometry_budget.exhausted());
        let mut ir = CadIr::empty();
        let mut endpoint_witnesses = BTreeMap::new();

        complete_support_uv_with_budget_and_endpoint_witnesses(
            &mut ir,
            &[],
            (&support_budget, &geometry_budget),
            (&support_budget, &geometry_budget),
            super::SupportUvCompletionScope {
                raises: &super::CompletionLedger::default(),
                endpoint_witnesses: &mut endpoint_witnesses,
                lane_work: crate::xt::carrier::support_uv::SupportUvLaneWork::default(),
                workers: cadmpeg_core::parallelism(),
            },
        )
        .expect("an exhausted local geometry slice skips completion");
        assert!(endpoint_witnesses.is_empty());
        assert!(ctx.resource_refusal().is_none());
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
    let retained = Some(Point2::new(5.0, 5.0));
    let continuation = Some(Point2::new(6.0, 6.0));

    let seeds = |linear_offset_surface| {
        ordered_support_uv_seed_candidates(
            serialized,
            None,
            retained,
            continuation,
            linear_offset_surface,
        )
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
            retained,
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
            retained,
            continuation,
            None,
        ]
    );
}

#[test]
fn a_completed_opposite_lane_seeds_in_place_of_a_serialized_opposite_value() {
    use super::SeedOrigin::Serialized;
    let opposite = Some(Point2::new(2.0, 2.0));
    let seeds =
        |serialized| ordered_support_uv_seed_candidates(serialized, opposite, None, None, false)[1];
    assert_eq!(seeds([None; 4]), (opposite, Serialized));
    let stated = Some(Point2::new(3.0, 3.0));
    assert_eq!(seeds([None, stated, None, None]), (stated, Serialized));
}

#[test]
fn only_serialized_values_take_the_serialized_origin() {
    use super::SeedOrigin::{Decoded, Serialized};
    let serialized = [Some(Point2::new(1.0, 1.0)), None, None, None];
    let continuation = Some(Point2::new(6.0, 6.0));
    let origins = |linear_offset_surface| {
        ordered_support_uv_seed_candidates(
            serialized,
            None,
            None,
            continuation,
            linear_offset_surface,
        )
        .map(|(_, origin)| origin)
    };
    assert_eq!(
        origins(true),
        [Decoded, Serialized, Serialized, Serialized, Serialized, Decoded, Decoded]
    );
    assert_eq!(
        origins(false),
        [Serialized, Serialized, Serialized, Serialized, Decoded, Decoded, Decoded]
    );
}

#[test]
fn oversized_serialized_lane_is_declined_before_geometry_work() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let surface_id =
            SurfaceId::mint("test:model:entity#synthetic:support-plane").expect("identity grammar");
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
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
        ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
            id: directrix.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(10.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("a unit line"),
            )),
            parameter_range: None,
            source_object: None,
        });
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
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
            source_object: None,
        });
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        // `(0.002 m, π/2)` is the profile point 2 mm along the line turned a
        // quarter about `z`; `(0.004 m, π)` turns the point 4 mm along it a
        // half turn.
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
fn support_uv_completion_budget_scales_with_chart_samples() {
    assert_eq!(
        super::support_uv_completion_budget_limit(0),
        super::MIN_SUPPORT_UV_COMPLETION_SAMPLES
    );
    assert_eq!(
        super::support_uv_completion_budget_limit(1_000),
        1_000 * super::SUPPORT_UV_COMPLETION_FITS_PER_CHART_SAMPLE
    );
}

#[test]
fn support_uv_completion_count_overflow_caps_at_the_model_ceiling() {
    assert_eq!(
        super::support_uv_completion_budget_limit(usize::MAX),
        super::MAX_SUPPORT_UV_COMPLETION_SAMPLES
    );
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
            ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
                id: surface_id.clone(),
                geometry: geometry.clone(),
                source_object: None,
            });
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
                // The original slice cannot admit the complete grid: the
                // fit is skipped and the session continues.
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
fn empty_support_uv_completion_does_not_index_unrelated_model_records() {
    let mut ir = CadIr::empty();
    for i in 0..1000 {
        ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
            cadmpeg_ir::ids::PointId::mint(format!("nx:model:point#{i}")).expect("identity"),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0., 0., 0.)).expect("point"),
            None,
        ));
    }
    let before = cadmpeg_core::serde_erase::json::to_value(&ir).expect("model serialization");
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = cadmpeg_core::decode::WorkBudget::new(100);
        let geometry_budget = GeometryWorkBudget::from_context(ctx, 100);
        let mut endpoint_witnesses = BTreeMap::new();
        assert!(!complete_support_uv_with_budget_and_endpoint_witnesses(
            &mut ir,
            &[],
            (&support_budget, &geometry_budget),
            (&support_budget, &geometry_budget),
            super::SupportUvCompletionScope {
                raises: &super::CompletionLedger::default(),
                endpoint_witnesses: &mut endpoint_witnesses,
                lane_work: crate::xt::carrier::support_uv::SupportUvLaneWork::default(),
                workers: cadmpeg_core::parallelism(),
            },
        )
        .expect("an empty candidate list needs no model index"));
        assert!(endpoint_witnesses.is_empty());
        super::complete_ext11_support_uv_with_budget(&mut ir, &[], &geometry_budget)
            .expect("empty serialized completion needs no model index");
        let validation = super::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
            ctx,
            &mut ir,
            &[],
            &std::collections::BTreeSet::new(),
            &support_budget,
            &geometry_budget,
            None,
        )
        .expect("empty invalidation needs no model index");
        assert!(!validation.lane_geometry_exhausted);
        assert!(validation.endpoint_witnesses.is_empty());
        assert!(ctx.resource_refusal().is_none());
    });
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&ir).expect("model serialization"),
        before
    );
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

/// [`intersection_on_blend`] whose blend spine is the curve of a second cube
/// edge with an intersection construction that states no support lane.
fn lane_on_blend_with_spine_lane() -> (CadIr, cadmpeg_ir::ids::ProceduralCurveId) {
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        legacy_cache::LegacyCache, procedural_curves::ProceduralCurveDefinition, ProceduralCurve,
    };
    let probe = crate::test_support::intersection::intersection_cube(1.0, 0.5)
        .expect("the intersection fixture");
    let spine_curve = probe.geometry.edges[1]
        .carrier
        .curve()
        .expect("an edge curve")
        .clone();
    let spine_index = probe
        .geometry
        .curves
        .iter()
        .position(|curve| curve.id == spine_curve)
        .expect("the spine curve");
    let mut ir = crate::test_support::intersection::intersection_on_blend(
        0.25,
        Some(spine_index),
        cadmpeg_ir::geometry::blends::BlendCrossSection::Circular,
    )
    .expect("the blend fixture");
    let supports = [0, 1].map(|index| ir.geometry.surfaces[index].id.clone());
    let spine = cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:intersection#spine")
        .expect("identity grammar");
    let definition = ProceduralCurveDefinition::Intersection {
        context: IntcurveSupportContext::try_new(
            supports.map(|surface| IntcurveSupportSide {
                surface: Some(surface),
                pcurve: None,
            }),
            [0.0, 1.0],
            [Vec::new(), Vec::new(), Vec::new()],
        )
        .expect("an intersection context"),
        asm: None,
        cache: Some(LegacyCache::try_new(0.5).expect("a cache tolerance")),
    };
    ir.geometry
        .add_procedural_curve(
            &spine_curve,
            ProceduralCurve::new(spine.clone(), definition),
        )
        .expect("the spine construction");
    (ir, spine)
}

#[test]
fn a_blend_lane_counts_the_complete_sides_of_its_spine_lanes() {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    let (mut ir, spine) = lane_on_blend_with_spine_lane();
    let blend = SurfaceId::mint("test:model:blend-surf#0").expect("identity grammar");
    let plane = ir.geometry.surfaces[0].id.clone();
    let count = |ir: &CadIr, surface: &SurfaceId| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        super::complete_blend_spine_lane_sides(&index, surface)
    };
    assert_eq!(count(&ir, &blend), 0);
    assert_eq!(count(&ir, &plane), 0);
    let lane = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        false,
    )
    .expect("a degree-1 lane");
    ir.geometry
        .procedural_curves
        .iter_mut()
        .find(|procedural| procedural.id == spine)
        .and_then(cadmpeg_ir::geometry::ProceduralCurve::intersection_context_mut)
        .expect("the spine intersection")
        .set_unmapped_pcurve(
            0,
            Some(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs: lane }),
        );
    assert_eq!(count(&ir, &blend), 1);
    assert_eq!(count(&ir, &plane), 0);
}

#[test]
fn a_blend_check_reads_the_incomplete_lanes_of_its_spine() {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    let (mut ir, spine) = lane_on_blend_with_spine_lane();
    let blend = SurfaceId::mint("test:model:blend-surf#0").expect("identity grammar");
    let plane = ir.geometry.surfaces[0].id.clone();
    let reads = |ir: &CadIr, surface: &SurfaceId| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        super::blend_check_reads_incomplete_lane(&index, surface)
    };
    assert!(reads(&ir, &blend));
    assert!(!reads(&ir, &plane));
    let lane = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        false,
    )
    .expect("a degree-1 lane");
    let context = ir
        .geometry
        .procedural_curves
        .iter_mut()
        .find(|procedural| procedural.id == spine)
        .and_then(cadmpeg_ir::geometry::ProceduralCurve::intersection_context_mut)
        .expect("the spine intersection");
    for side in 0..2 {
        context.set_unmapped_pcurve(
            side,
            Some(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: lane.clone(),
            }),
        );
    }
    assert!(!reads(&ir, &blend));
}

/// [`blend_on_offset_spine`] with a cache-backed intersection of the first
/// blend support and the blend, whose chart is the rail of the blend on that
/// support and states `chordal_error`. Returns the model, the intersection,
/// and its pending lane entry.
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
    // The ball centre projects onto the support plane at its contact.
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
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(1, knots.clone(), rail.clone(), None, false)
                .expect("a rail chart"),
        )),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [support, blend].map(|surface| IntcurveSupportSide {
                            surface: Some(surface),
                            pcurve: None,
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
fn a_lane_reproduces_its_chart_within_the_modeller_linear_precision() {
    use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    // A chart that states a chordal error below binary64 resolution, with
    // its middle point off the first support plane by a tenth of the
    // modeller linear precision.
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
fn a_certified_lane_end_that_evaluates_off_its_chart_end_rejects_the_lane() {
    let chart = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
    ];
    let tolerance = 0.1;
    assert!(super::certified_lane_ends_reproduce_chart(
        [
            Some(Point3::new(0.0, 0.05, 0.0)),
            Some(Point3::new(2.0, 0.0, 0.05))
        ],
        &chart,
        tolerance,
    ));
    assert!(super::certified_lane_ends_reproduce_chart(
        [None, Some(Point3::new(2.0, 0.0, 0.0))],
        &chart,
        tolerance,
    ));
    assert!(!super::certified_lane_ends_reproduce_chart(
        [
            Some(Point3::new(0.0, 0.0, 0.0)),
            Some(Point3::new(2.0, 5.0, 0.0))
        ],
        &chart,
        tolerance,
    ));
    assert!(!super::certified_lane_ends_reproduce_chart(
        [None, None],
        &[],
        tolerance
    ));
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
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertices[index].clone(),
            point,
            tolerance: None,
        });
    }
    ir.geometry.edges.push(Edge {
        id: EdgeId::mint("test:model:entity#synthetic:edge").expect("identity grammar"),
        carrier: EdgeCarrier::new(Some(curve.clone()), Some([1.0, 3.0])).unwrap(),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            vertices[0].clone(),
            vertices[1].clone(),
        )),
        tolerance: None,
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
    // The sample at `3 + 1e-12` lies past the interval and on the end vertex.
    assert_eq!(off_edge(&ir), [true, false, false, false, true]);

    ir.geometry.edges[0].set_param_range(None);
    assert_eq!(off_edge(&ir), [false; 5]);

    ir.geometry.edges.clear();
    assert_eq!(off_edge(&ir), [false; 5]);
}

#[test]
fn a_completed_opposite_lane_point_reads_as_the_serialized_opposite_value() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::math::Vector3;

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        )
        .expect("plane"),
    ));
    let nurbs = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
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
        .expect("valid test surface"),
    ));
    let lane = super::linear_pcurve_geometry(
        &[0.0, 1.0],
        &[Point2::new(250.0, 500.0), Point2::new(750.0, 125.0)],
        [None, None],
    )
    .expect("lane");
    let empty = CadIr::empty();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&empty);
    let serialized = super::SerializedSupportUv::from_values([None, Some(vec![[0.75, 0.125]])]);
    let stated = super::serialized_support_uv_seed_candidates(&index, &nurbs, &serialized, 0, 0)[1];
    let seed = |samples| super::opposite_lane_seed(&index, (&nurbs, &plane), &lane, (1, samples));
    assert_eq!(seed(2), stated);
    assert_eq!(seed(3), None);
}

#[test]
fn a_lane_that_exhausts_its_geometry_work_leaves_the_next_lane_whole() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let lane_work = super::SupportUvLaneWork::default();
    let phase = GeometryWorkBudget::from_context(&ctx, MAX_SUPPORT_UV_LANE_GEOMETRY_WORK * 2);
    let lane = lane_work
        .admit(&phase)
        .expect("the phase holds a whole lane slice");

    assert_eq!(lane.remaining(), MAX_SUPPORT_UV_LANE_GEOMETRY_WORK);
    assert!(lane.charge_by(MAX_SUPPORT_UV_LANE_GEOMETRY_WORK));
    assert!(!lane.charge());

    let later_lane = lane_work
        .admit(&phase)
        .expect("the phase holds a second whole lane slice");
    assert_eq!(later_lane.remaining(), MAX_SUPPORT_UV_LANE_GEOMETRY_WORK);
    assert!(later_lane.charge_by(MAX_SUPPORT_UV_LANE_GEOMETRY_WORK));
}

#[test]
fn support_uv_lane_count_overflow_caps_at_the_lane_ceiling() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let phase = GeometryWorkBudget::from_context(&ctx, usize::MAX);
    let lane = super::SupportUvLaneWork::default()
        .admit(&phase)
        .expect("the phase holds a whole lane slice");
    assert_eq!(lane.remaining(), MAX_SUPPORT_UV_LANE_GEOMETRY_WORK);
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
        .push(cadmpeg_ir::geometry::Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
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
            source_object: None,
        });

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
                            },
                            IntcurveSupportSide {
                                surface: None,
                                pcurve: None,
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
        base_ir.geometry.curves.push(Curve {
            id: curve_id,
            geometry: CurveGeometry::Procedural {
                construction: proc_id.clone(),
                cache: Some(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(2.0, 3.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            },
            parameter_range: None,
            source_object: None,
        });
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
                                pcurve: None,
                            },
                            IntcurveSupportSide {
                                surface: Some(surface_id.clone()),
                                pcurve: None,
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
        base_ir.geometry.curves.push(Curve {
            id: ext_curve_id,
            geometry: CurveGeometry::Procedural {
                construction: ext_proc_id.clone(),
                cache: None,
            },
            parameter_range: None,
            source_object: None,
        });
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

mod completed_departure;
mod equivalence;
mod lane_work;
mod ordered_attempts;

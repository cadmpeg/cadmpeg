// SPDX-License-Identifier: Apache-2.0
use super::finite_parameter_sample;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportContext,
    intersection_curves::IntcurveSupportSide,
    pcurve::{Pcurve, PcurveGeometry},
    procedural_curves::ProceduralCurveDefinition,
    Curve, CurveGeometry, ProceduralCurve,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, ProceduralCurveId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, PcurveUse, Sense};

#[test]
#[cfg(target_pointer_width = "64")]
fn pcurve_sample_refuses_inexact_ordinal_and_count() {
    fn assert_refused(value: impl Into<Option<f64>>) {
        assert!(value.into().is_none());
    }
    assert_refused(finite_parameter_sample(
        [0.0, 1.0],
        9_007_199_254_740_993,
        9_007_199_254_740_994,
    ));
    assert_refused(finite_parameter_sample(
        [0.0, 1.0],
        1,
        9_007_199_254_740_993,
    ));
}

#[test]
fn wide_pcurve_sample_grid_keeps_finite_quarter_points() {
    let range = [-f64::MAX, f64::MAX];
    assert_eq!(
        finite_parameter_sample(range, 0, 4).expect("quarter sample indices are exact"),
        -f64::MAX
    );
    assert!(
        (finite_parameter_sample(range, 1, 4).expect("quarter sample indices are exact")
            / f64::MAX
            + 0.5)
            .abs()
            <= f64::EPSILON
    );
    assert_eq!(
        finite_parameter_sample(range, 2, 4).expect("quarter sample indices are exact"),
        0.0
    );
    assert!(
        (finite_parameter_sample(range, 3, 4).expect("quarter sample indices are exact")
            / f64::MAX
            - 0.5)
            .abs()
            <= f64::EPSILON
    );
    assert_eq!(
        finite_parameter_sample(range, 4, 4).expect("quarter sample indices are exact"),
        f64::MAX
    );
}

#[test]
fn completion_transfer_count_overflow_caps_at_the_model_ceiling() {
    assert_eq!(
        super::completion_transfer_budget_limit(usize::MAX),
        super::MAX_COMPLETION_TRANSFER_SAMPLES
    );
}

#[test]
fn model_wide_intersection_completion_revisits_prior_coedge_incidence() {
    let known_surface =
        SurfaceId::mint("test:model:entity#nx:test:surface-known").expect("identity grammar");
    let completed_surface =
        SurfaceId::mint("test:model:entity#nx:test:surface-completed").expect("identity grammar");
    let curve = CurveId::mint("nx:s0:intersection-crv#0").expect("identity grammar");
    let procedural_id = ProceduralCurveId::mint("nx:s0:intersection#0").expect("identity grammar");
    let edge_id = EdgeId::mint("nx:s1:edge#0").expect("identity grammar");
    let loop_id = LoopId::mint("nx:s1:loop#0").expect("identity grammar");
    let face_id = FaceId::mint("nx:s1:face#0").expect("identity grammar");
    let coedge_id = CoedgeId::mint("nx:s0:fin#0").expect("identity grammar");
    let pcurve_id = PcurveId::mint("nx:s1:pcurve#0").expect("identity grammar");
    let vertex_id = VertexId::mint("nx:s1:vertex#0").expect("identity grammar");

    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction: procedural_id.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                procedural_id,
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(known_surface),
                                pcurve: None,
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
            ),
        )
        .unwrap();
    ir.geometry.coedges.push(Coedge {
        id: coedge_id,
        owner_loop: loop_id.clone(),
        edge: edge_id.clone(),
        radial_next: CoedgeId::mint("nx:s0:fin#0").expect("identity grammar"),
        sense: Sense::Forward,
        pcurves: vec![PcurveUse {
            pcurve: pcurve_id.clone(),
            isoparametric: None,
            parameter_range: None,
        }],
        use_curve: None,
    });

    ({
        let mut index = super::IntersectionIncidenceIndex::default();
        index.complete_from_stream(&mut ir, super::IntersectionEntityStarts::default());

        let later_starts = super::IntersectionEntityStarts {
            loops: ir.geometry.loops.len(),
            faces: ir.geometry.faces.len(),
            edges: ir.geometry.edges.len(),
            coedges: ir.geometry.coedges.len(),
            pcurves: ir.geometry.pcurves.len(),
            procedural_curves: ir.geometry.procedural_curves.len(),
        };
        ir.geometry.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: face_id.clone(),
            shell: ShellId::mint("nx:s1:shell#0").expect("identity grammar"),
            surface: completed_surface.clone(),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
            name: None,
            color: None,
            tolerance: None,
        });
        ir.geometry.loops.push(Loop {
            id: loop_id,
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![CoedgeId::mint("nx:s0:fin#0").expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        });
        ir.geometry.edges.push(Edge {
            id: edge_id,
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(
                CurveId::mint("nx:s0:intersection-crv#0").expect("identity grammar"),
            )),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_id.clone(),
                vertex_id,
            )),
            tolerance: None,
        });
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_id,
            geometry: PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                )
                .unwrap(),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });

        index.complete_from_stream(&mut ir, later_starts);
        let procedural = &ir.geometry.procedural_curves[0];
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            panic!("test construction is not an intersection");
        };
        assert!(context.sides()[1].surface.is_none());
        assert!(context.sides()[1].pcurve.is_none());

        index.complete_from_model(&mut ir);
        let procedural = &ir.geometry.procedural_curves[0];
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            panic!("test construction is not an intersection");
        };
        assert_eq!(context.sides()[1].surface, Some(completed_surface));
        assert_eq!(
            context.sides()[1].pcurve,
            Some(
                PcurveGeometry::Line(
                    cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                        Point2::new(0.0, 0.0),
                        Point2::new(1.0, 0.0)
                    )
                    .unwrap()
                )
                .into()
            )
        );
    });
}

/// The unit cube with one line pcurve on its first coedge's face, offered as
/// a deferred FIN pcurve whose ends missed the edge vertices before lane
/// completion when `missed_before_completion` holds, and the number of uses
/// the deferred pass attaches by assumption.
fn deferred_fin_pcurve_attachment(
    pcurve_ends: impl FnOnce([Point2; 2]) -> [Point2; 2],
    support_absent: bool,
    missed_before_completion: bool,
) -> (CadIr, super::DeferredFinAttachment) {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let coedge = ir.geometry.coedges[0].clone();
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .expect("the coedge edge")
        .clone();
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.loops.contains(&coedge.owner_loop))
        .expect("the coedge face")
        .clone();
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the face surface")
        .geometry
    else {
        panic!("the cube states planes");
    };
    let origin = plane.origin().get();
    let reference = plane.frame().reference().as_raw();
    let axis = plane.frame().axis().as_raw();
    let binormal = [
        axis.y * reference.z - axis.z * reference.y,
        axis.z * reference.x - axis.x * reference.z,
        axis.x * reference.y - axis.y * reference.x,
    ];
    let position = |vertex: &VertexId| {
        let point = &ir
            .geometry
            .vertices
            .iter()
            .find(|candidate| &candidate.id == vertex)
            .expect("the edge vertex")
            .point;
        let point = ir
            .geometry
            .points
            .iter()
            .find(|candidate| &candidate.id == point)
            .expect("the vertex point")
            .position()
            .get();
        let delta = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
        Point2::new(
            delta[0] * reference.x + delta[1] * reference.y + delta[2] * reference.z,
            delta[0] * binormal[0] + delta[1] * binormal[1] + delta[2] * binormal[2],
        )
    };
    let [start, end] = pcurve_ends([
        position(edge.start().unwrap()),
        position(edge.end().unwrap()),
    ]);
    let pcurve = PcurveId::mint("test:model:pcurve#deferred").expect("identity grammar");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                start,
                Point2::new(end.u - start.u, end.v - start.v),
            )
            .expect("a line pcurve"),
        ),
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    });
    let support = if support_absent {
        SurfaceId::mint("test:model:surf#absent").expect("identity grammar")
    } else {
        face.surface
    };
    let deferred = [super::DeferredFinPcurve {
        coedge: coedge.id,
        edge: edge.id,
        support,
        pcurve,
        witness_range: Some([0.0, 1.0]),
        use_range: Some([0.0, 1.0]),
        missed_before_completion,
    }];
    let assumed = crate::test_support::with_decode_context(|ctx| {
        let budget = super::GeometryWorkBudget::from_context(ctx, 10_000);
        super::attach_deferred_fin_pcurves_with_budget(&mut ir, &deferred, &budget)
            .expect("the deferred pass completes")
    });
    (ir, assumed)
}

#[test]
fn a_deferred_fin_pcurve_that_reaches_its_edge_vertices_attaches() {
    let (ir, outcome) = deferred_fin_pcurve_attachment(|ends| ends, false, false);
    assert_eq!(outcome.assumed, 0);
    assert_eq!(outcome.rejected, 0);
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
}

#[test]
fn a_deferred_fin_pcurve_that_misses_its_edge_vertices_stays_unattached() {
    let (ir, outcome) = deferred_fin_pcurve_attachment(
        |[start, end]| {
            [
                Point2::new(start.u + 0.5, start.v + 0.5),
                Point2::new(end.u + 0.5, end.v + 0.5),
            ]
        },
        false,
        false,
    );
    assert_eq!(outcome.assumed, 0);
    assert_eq!(outcome.rejected, 1);
    assert!(ir.geometry.coedges[0].pcurves.is_empty());
}

#[test]
fn a_deferred_fin_pcurve_on_an_unevaluated_support_attaches_by_assumption() {
    let (ir, outcome) = deferred_fin_pcurve_attachment(|ends| ends, true, false);
    assert_eq!(outcome.assumed, 1);
    assert_eq!(outcome.rejected, 0);
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
}

#[test]
fn a_deferred_fin_pcurve_that_missed_before_completion_and_stays_unevaluated_stays_unattached() {
    let (ir, outcome) = deferred_fin_pcurve_attachment(|ends| ends, true, true);
    assert_eq!(outcome.assumed, 0);
    assert_eq!(outcome.rejected, 1);
    assert!(ir.geometry.coedges[0].pcurves.is_empty());
}

#[test]
fn a_deferred_fin_pcurve_that_missed_before_completion_attaches_when_its_ends_reach_the_vertices() {
    let (ir, outcome) = deferred_fin_pcurve_attachment(|ends| ends, false, true);
    assert_eq!(outcome.assumed, 0);
    assert_eq!(outcome.rejected, 0);
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
}

/// The surfaces of the faces that use `edge` in `ir`.
fn edge_face_surfaces(ir: &CadIr, edge: &EdgeId) -> Vec<SurfaceId> {
    ir.geometry
        .coedges
        .iter()
        .filter(|coedge| &coedge.edge == edge)
        .filter_map(|coedge| {
            let face = &ir
                .geometry
                .loops
                .iter()
                .find(|loop_| loop_.id == coedge.owner_loop)?
                .face;
            ir.geometry
                .faces
                .iter()
                .find(|candidate| &candidate.id == face)
                .map(|face| face.surface.clone())
        })
        .collect()
}

#[test]
fn a_null_intersection_support_takes_the_surface_of_every_edge_on_the_curve() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let first = ir.geometry.edges[0].id.clone();
    let first_surfaces = edge_face_surfaces(&ir, &first);
    let second_index = ir
        .geometry
        .edges
        .iter()
        .position(|edge| {
            let surfaces = edge_face_surfaces(&ir, &edge.id);
            edge.id != first
                && surfaces
                    .iter()
                    .filter(|surface| first_surfaces.contains(surface))
                    .count()
                    == 1
        })
        .expect("a second edge on one face of the first edge");
    let second_surfaces = edge_face_surfaces(&ir, &ir.geometry.edges[second_index].id);
    let shared = first_surfaces
        .iter()
        .find(|surface| second_surfaces.contains(surface))
        .expect("the shared face surface")
        .clone();
    let named = first_surfaces
        .iter()
        .find(|surface| **surface != shared)
        .expect("the other face surface of the first edge")
        .clone();
    let curve = ir.geometry.edges[0]
        .curve()
        .cloned()
        .expect("cube edge curve");
    ir.geometry.edges[second_index].carrier =
        cadmpeg_ir::topology::EdgeCarrier::Curve(curve.clone());
    let _attached = ir.geometry.add_procedural_curve(
        &curve,
        ProceduralCurve::new(
            ProceduralCurveId::mint("xt:test:intersection#0").expect("identity grammar"),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::try_new(
                    [
                        IntcurveSupportSide {
                            surface: Some(named),
                            pcurve: None,
                        },
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                    ],
                    [0.0, 1.0],
                    [Vec::new(), Vec::new(), Vec::new()],
                )
                .expect("support context"),
                asm: None,
                cache: None,
            },
        ),
    );

    super::complete_intersection_supports_from_edge_incidence(&mut ir);

    let ProceduralCurveDefinition::Intersection { context, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        panic!("intersection");
    };
    assert_eq!(context.sides()[1].surface.as_ref(), Some(&shared));
}

#[test]
fn a_deferred_fin_pcurve_check_takes_its_own_slice_of_an_exhausted_budget() {
    let (mut ir, _) = deferred_fin_pcurve_attachment(|ends| ends, false, false);
    let pcurves = std::mem::take(&mut ir.geometry.coedges[0].pcurves);
    let coedge = ir.geometry.coedges[0].clone();
    let edge = coedge.edge.clone();
    let support = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id == coedge.owner_loop)
        .and_then(|loop_| ir.geometry.faces.iter().find(|face| face.id == loop_.face))
        .map(|face| face.surface.clone())
        .expect("the coedge face");
    let deferred = [super::DeferredFinPcurve {
        coedge: coedge.id,
        edge,
        support,
        pcurve: pcurves[0].pcurve.clone(),
        witness_range: Some([0.0, 1.0]),
        use_range: Some([0.0, 1.0]),
        missed_before_completion: false,
    }];
    let outcome = crate::test_support::with_decode_context(|ctx| {
        let budget = super::GeometryWorkBudget::from_context(ctx, 1);
        budget.exhaust();
        super::attach_deferred_fin_pcurves_with_budget(&mut ir, &deferred, &budget)
            .expect("the deferred pass completes")
    });
    assert_eq!(outcome.assumed, 0);
    assert_eq!(outcome.rejected, 0);
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
}

mod reversal;
mod serialized_intersections;

#[test]
fn a_cache_raise_check_stops_at_its_lane_slice_and_leaves_the_model_budget() {
    use crate::test_support::intersection::{intersection_cube, with_plane_lanes};
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use crate::xt::carrier::support_uv::CompletionLedger;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;

    const SERIALIZED: f64 = 1.0e-7;
    const EFFECTIVE: f64 = 1.0e-3;
    const MODEL_WORK: usize = 1 << 24;
    let mut ir = intersection_cube(1.0, SERIALIZED).expect("the intersection fixture");
    with_plane_lanes(&mut ir, [true, true]).expect("complete plane lanes");
    let construction = ir.geometry.procedural_curves[0].id.clone();
    let ledger = CompletionLedger::default();
    ledger.require(
        &construction,
        FitTolerance::try_new(EFFECTIVE).expect("a fit tolerance"),
    );
    let cache_tolerance = |ir: &CadIr| {
        ir.geometry.procedural_curves[0]
            .cache_fit_tolerance()
            .map(FitTolerance::get)
    };
    crate::test_support::with_decode_context(|ctx| {
        let mut checked = ir.clone();
        let model = GeometryWorkBudget::from_context(ctx, MODEL_WORK);
        let unverified = super::raise_cache_tolerances_within_lane_work(
            &mut checked,
            &ledger,
            &model,
            super::MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK,
        )
        .expect("the check stays within session limits");
        assert_eq!(unverified, 0);
        assert_eq!(cache_tolerance(&checked), Some(SERIALIZED));

        let model = GeometryWorkBudget::from_context(ctx, MODEL_WORK);
        let unverified =
            super::raise_cache_tolerances_within_lane_work(&mut ir, &ledger, &model, 1)
                .expect("the check stays within session limits");
        assert_eq!(unverified, 1);
        assert_eq!(cache_tolerance(&ir), Some(EFFECTIVE));
        assert!(!model.exhausted());
        assert!(model.remaining() >= MODEL_WORK - 1);
    });
}

#[test]
fn boundary_attempts_skip_decided_probes_and_retry_at_the_shared_remainder() {
    crate::test_support::with_decode_context(|ctx| {
        let geometry = super::GeometryWorkBudget::from_context(ctx, 3);
        let transfers = super::WorkBudget::new(2);
        let mut accepted = Vec::new();
        super::boundary_attempts(
            (&[0, 1, 2, 3], 1),
            (&geometry, &transfers),
            &mut accepted,
            |results, &i| i != 1 || results.is_empty(),
            (|_| [None, None], |_, _| false),
            |_, work, transfer, _| Ok((work.charge_by(2), transfer.charge())),
            |results, &i, value| results.push((i, value)),
        )
        .unwrap();
        assert_eq!(
            accepted,
            [(0, (true, true)), (2, (false, true)), (3, (false, false))]
        );
        assert!(geometry.exhausted());
        assert!(transfers.exhausted());
    });
}

#[test]
fn boundary_attempts_rejects_exhausted_forks_and_stops_when_transfers_exhaust() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    crate::test_support::with_decode_context(|ctx| {
        // 1. A speculative fork whose geometry budget exhausts is rejected and
        //    re-evaluated serially at the parent remainder.
        let geometry = super::GeometryWorkBudget::from_context(ctx, 10);
        let transfers = super::WorkBudget::new(10);
        let serial_runs = AtomicUsize::new(0);
        let ctx_addr = std::ptr::from_ref(ctx).addr();
        let mut results = Vec::new();
        super::boundary_attempts(
            (&[0usize, 1], 2),
            (&geometry, &transfers),
            &mut results,
            |_, _| true,
            (|_| [None, None], |_, _| false),
            |&task, work, _, _| {
                if task == 0 {
                    assert!(work.consume_work(6).is_ok());
                    return Ok((true, work.remaining()));
                }
                if std::ptr::from_ref(work.ctx).addr() != ctx_addr {
                    // Exhaust the larger wave snapshot (10) while returning Ok.
                    assert!(work.consume_work(11).is_err());
                    assert!(work.exhausted());
                    return Ok((false, 999));
                }
                serial_runs.fetch_add(1, Ordering::SeqCst);
                let rem = work.remaining();
                let ok = work.consume_work(4).is_ok();
                Ok((ok, rem))
            },
            |results, &task, value| results.push((task, value)),
        )
        .unwrap();
        assert_eq!(results, [(0, (true, 4)), (1, (true, 4))]);
        assert!(!geometry.exhausted());
        assert_eq!(geometry.remaining(), 0);
        if cadmpeg_core::parallelism() > 1 {
            assert_eq!(serial_runs.load(Ordering::SeqCst), 1);
        }

        // 2. A speculative fork whose transfer budget exhausts is rejected and
        //    re-evaluated serially.
        let geometry = super::GeometryWorkBudget::from_context(ctx, 10);
        let transfers = super::WorkBudget::new(5);
        let mut results = Vec::new();
        super::boundary_attempts(
            (&[0usize, 1], 2),
            (&geometry, &transfers),
            &mut results,
            |_, _| true,
            (|_| [None, None], |_, _| false),
            |&task, work, transfer, _| {
                if task == 0 {
                    assert!(transfer.charge_by(3));
                    return Ok((true, transfer.remaining()));
                }
                if std::ptr::from_ref(work.ctx).addr() != ctx_addr {
                    assert!(!transfer.charge_by(6));
                    assert!(transfer.exhausted());
                    return Ok((false, 999));
                }
                let rem = transfer.remaining();
                let ok = transfer.charge_by(2);
                Ok((ok, rem))
            },
            |results, &task, value| results.push((task, value)),
        )
        .unwrap();
        assert_eq!(results, [(0, (true, 2)), (1, (true, 2))]);
        assert!(!transfers.exhausted());
        assert_eq!(transfers.remaining(), 0);

        // 3. When the transfer budget is exhausted, `ahead` stops speculating
        //    so every item runs on the caller context without forking.
        let geometry = super::GeometryWorkBudget::from_context(ctx, 10);
        let transfers = super::WorkBudget::new(1);
        transfers.exhaust();
        let mut results = Vec::new();
        super::boundary_attempts(
            (&[0usize, 1, 2], 4),
            (&geometry, &transfers),
            &mut results,
            |_, _| true,
            (|_| [None, None], |_, _| false),
            |&task, work, _, _| {
                assert_eq!(std::ptr::from_ref(work.ctx).addr(), ctx_addr);
                Ok(task)
            },
            |results, _, value| results.push(value),
        )
        .unwrap();
        assert_eq!(results, [0, 1, 2]);
    });
}

#[test]
fn exact_boundary_pair_matches_serial_refusal_when_geometry_budget_exhausts() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::NonNegativeReal;

    let mut ir = CadIr::empty();
    let curve_id = CurveId::mint("nx:s0:curve#0").unwrap();
    let proc_id = ProceduralCurveId::mint("nx:s0:intersection#0").unwrap();
    let cyl_a = SurfaceId::mint("nx:s0:surface#0").unwrap();
    let cyl_b = SurfaceId::mint("nx:s0:surface#1").unwrap();
    ir.geometry.curves.push(Curve {
        id: curve_id.clone(),
        parameter_range: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    for id in [&cyl_a, &cyl_b] {
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            )),
            source_object: None,
        });
    }
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let task = super::ExactBoundary {
        id: &proc_id,
        owner: &curve_id,
        supports: [&cyl_a, &cyl_b],
        endpoints: [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        range: [0.0, std::f64::consts::TAU],
        tolerance: NonNegativeReal::new(1.0e-5).unwrap(),
    };
    crate::test_support::with_decode_context_over(
        &[],
        |policy| policy.limits.max_entities = 0,
        |ctx| {
            assert!(ctx.charge_entities(1, "fuse").is_err());
            let geometry = super::GeometryWorkBudget::from_context(ctx, 1);
            assert!(geometry.consume_work(2).is_err());
            assert!(geometry.exhausted());
            let transfers = super::WorkBudget::new(16);
            let grids = super::BlendGrids::new();
            let mut local = super::LaneGrids::new(&grids);
            let result =
                super::exact_boundary_pair(&index, &task, &geometry, &transfers, &mut local);
            assert!(
                matches!(result, Err(cadmpeg_core::CodecError::ResourceLimit(_))),
                "expected resource refusal on exhausted geometry budget, got {result:?}"
            );
        },
    );
}

#[test]
fn exact_boundary_pcurve_uses_trimmed_edge_parameter_range() {
    use crate::test_support::intersection::intersection_cube;
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use crate::xt::carrier::support_uv::CompletionLedger;
    use crate::xt::emitted::evaluate::{pcurve_uv, surface_point};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{IncreasingParameterInterval, ParameterInterval};
    use cadmpeg_ir::AnnotationBuilder;

    // Cube edge[0] runs along x in [0, 1]. Give the intersection chart a
    // wider context domain [0.0, 3.0] along x while trimming the edge to
    // [0.5, 1.5], then verify the completed Line pcurves map t=0.5..1.5 onto
    // the edge vertices rather than mapping the vertices across [0.0, 3.0].
    let mut ir = intersection_cube(1000.0, 1.0e-5).expect("the intersection fixture");
    let curve_id = ir.geometry.edges[0].carrier.curve().unwrap().clone();
    let v_start = ir.geometry.edges[0].start().unwrap().clone();
    let v_end = ir.geometry.edges[0].end().unwrap().clone();
    let p_start = ir
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == v_start)
        .unwrap()
        .point
        .clone();
    let p_end = ir
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == v_end)
        .unwrap()
        .point
        .clone();
    let start_pt = ir
        .geometry
        .points
        .iter()
        .find(|p| p.id == p_start)
        .unwrap()
        .position()
        .get();
    let end_pt = ir
        .geometry
        .points
        .iter()
        .find(|p| p.id == p_end)
        .unwrap()
        .position()
        .get();
    let wide_start = Point3::new(
        start_pt.x - 0.5 * (end_pt.x - start_pt.x),
        start_pt.y - 0.5 * (end_pt.y - start_pt.y),
        start_pt.z - 0.5 * (end_pt.z - start_pt.z),
    );
    let wide_end = Point3::new(
        end_pt.x + 1.5 * (end_pt.x - start_pt.x),
        end_pt.y + 1.5 * (end_pt.y - start_pt.y),
        end_pt.z + 1.5 * (end_pt.z - start_pt.z),
    );
    let mid_pt = Point3::new(
        f64::midpoint(wide_start.x, wide_end.x),
        f64::midpoint(wide_start.y, wide_end.y),
        f64::midpoint(wide_start.z, wide_end.z),
    );
    let wide_chart = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.5, 3.0, 3.0],
        vec![wide_start, mid_pt, wide_end],
        None,
        false,
    )
    .unwrap();
    let construction = ir.geometry.procedural_curves[0].id.clone();
    ir.geometry
        .curves
        .iter_mut()
        .find(|c| c.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Procedural {
        construction,
        cache: Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(wide_chart)),
    };
    ir.geometry.edges[0].set_param_range(Some(ParameterInterval::from(
        IncreasingParameterInterval::new([0.5, 1.5]).unwrap(),
    )));
    ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1.0e-5);
    ir.geometry.procedural_curves[0].edit_definition(|def| match def {
        ProceduralCurveDefinition::Intersection { context, .. } => {
            *context = cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                context.sides().clone(),
                [0.0, 3.0],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap();
            true
        }
        _ => false,
    });

    crate::test_support::with_decode_context(|ctx| {
        let mut annotations = AnnotationBuilder::new();
        let ledger = CompletionLedger::default();
        let transfers = super::WorkBudget::new(1024);
        let geometry = GeometryWorkBudget::from_context(ctx, 1 << 20);
        super::complete_exact_boundary_intersection_pcurves_with_budget(
            &mut ir,
            &mut annotations,
            (0, &ledger),
            &transfers,
            &geometry,
        )
        .unwrap();

        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("expected intersection curve");
        };
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        for side in context.sides() {
            let pcurve = side.pcurve.as_ref().expect("completed exact pcurve");
            let surface = side.surface.as_ref().unwrap();
            let surf = &index
                .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
                .unwrap()
                .geometry;
            for (t, expected) in [(0.5, start_pt), (1.5, end_pt)] {
                let uv = pcurve_uv(ctx, &pcurve.geometry, t).unwrap().unwrap().get();
                let point = surface_point(ctx, surf, uv.u, uv.v).unwrap().unwrap().get();
                let err = Point3::distance(point, expected);
                assert!(err <= 1.0e-5, "endpoint t={t} off by {err} mm");
            }
        }
    });
}

#[test]
fn intersection_incidence_index_interned_matches_canonical_order() {
    use cadmpeg_ir::geometry::{
        SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    let surf_a = SurfaceId::mint("nx:s0:surface#10").unwrap();
    let surf_b = SurfaceId::mint("nx:s0:surface#20").unwrap();
    let surf_c = SurfaceId::mint("nx:s0:surface#30").unwrap();
    let curve_ids = [
        CurveId::mint("nx:s0:intersection-crv#30").unwrap(),
        CurveId::mint("nx:s0:intersection-crv#10").unwrap(),
        CurveId::mint("nx:s0:intersection-crv#20").unwrap(),
    ];
    let mut ir = CadIr::empty();
    let plane = |origin| {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                origin,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ))
    };
    for (idx, sid) in [&surf_a, &surf_b, &surf_c].into_iter().enumerate() {
        let z = f64::from(u32::try_from(idx).unwrap());
        ir.geometry.surfaces.push(Surface {
            id: sid.clone(),
            geometry: plane(Point3::new(0.0, 0.0, z)),
            source_object: None,
        });
    }

    let make_pcurve = |y: f64| {
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, y),
                Point2::new(1.0, y),
            )
            .unwrap(),
        )
    };
    for (i, cid) in curve_ids.iter().enumerate() {
        let offset = f64::from(u32::try_from(i).unwrap());
        let proc_id = ProceduralCurveId::mint(format!("nx:s0:intersection-proc#{i}")).unwrap();
        let face_a = FaceId::mint(format!("nx:s0:face#a{i}")).unwrap();
        let face_b = FaceId::mint(format!("nx:s0:face#b{i}")).unwrap();
        let loop_a = LoopId::mint(format!("nx:s0:loop#a{i}")).unwrap();
        let loop_b = LoopId::mint(format!("nx:s0:loop#b{i}")).unwrap();
        let edge_id = EdgeId::mint(format!("nx:s0:edge#{i}")).unwrap();
        let pcurve_a = PcurveId::mint(format!("nx:s0:pcurve#a{i}")).unwrap();
        let pcurve_b = PcurveId::mint(format!("nx:s0:pcurve#b{i}")).unwrap();
        let vtx = VertexId::mint(format!("nx:s0:vertex#{i}")).unwrap();

        ir.geometry.curves.push(Curve {
            id: cid.clone(),
            parameter_range: None,
            geometry: CurveGeometry::Procedural {
                construction: proc_id.clone(),
                cache: Some(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, offset, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            },
            source_object: None,
        });
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id,
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::without_discontinuities(
                    [
                        IntcurveSupportSide {
                            surface: Some(surf_a.clone()),
                            pcurve: None,
                        },
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                    ],
                    [0.0, 1.0],
                )
                .unwrap(),
                asm: None,
                cache: None,
            },
        ));
        ir.geometry.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: face_a.clone(),
            shell: ShellId::mint("nx:s0:shell#0").unwrap(),
            surface: surf_a.clone(),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_a.clone()]),
            name: None,
            color: None,
            tolerance: None,
        });
        ir.geometry.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: face_b.clone(),
            shell: ShellId::mint("nx:s0:shell#0").unwrap(),
            surface: surf_b.clone(),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_b.clone()]),
            name: None,
            color: None,
            tolerance: None,
        });
        ir.geometry.loops.push(Loop {
            id: loop_a.clone(),
            face: face_a,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![CoedgeId::mint(format!("nx:s0:fin#a{i}")).unwrap()],
                    Vec::new(),
                )
                .unwrap(),
            ),
        });
        ir.geometry.loops.push(Loop {
            id: loop_b.clone(),
            face: face_b,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![CoedgeId::mint(format!("nx:s0:fin#b{i}")).unwrap()],
                    Vec::new(),
                )
                .unwrap(),
            ),
        });
        ir.geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(cid.clone())),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vtx.clone(), vtx)),
            tolerance: None,
        });
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_a.clone(),
            geometry: make_pcurve(offset + 1.0),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_b.clone(),
            geometry: make_pcurve(offset + 10.0),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
        ir.geometry.coedges.push(Coedge {
            id: CoedgeId::mint(format!("nx:s0:fin#a{i}")).unwrap(),
            owner_loop: loop_a,
            edge: edge_id.clone(),
            radial_next: CoedgeId::mint(format!("nx:s0:fin#b{i}")).unwrap(),
            sense: Sense::Forward,
            pcurves: vec![PcurveUse {
                pcurve: pcurve_a,
                isoparametric: None,
                parameter_range: None,
            }],
            use_curve: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: CoedgeId::mint(format!("nx:s0:fin#b{i}")).unwrap(),
            owner_loop: loop_b,
            edge: edge_id,
            radial_next: CoedgeId::mint(format!("nx:s0:fin#a{i}")).unwrap(),
            sense: Sense::Reversed,
            pcurves: vec![PcurveUse {
                pcurve: pcurve_b,
                isoparametric: None,
                parameter_range: None,
            }],
            use_curve: None,
        });
    }

    let mut index = super::IntersectionIncidenceIndex::default();
    let affected = index.index_stream(&ir, super::IntersectionEntityStarts::default());
    let sorted_curves: Vec<_> = affected
        .iter()
        .map(|&idx| index.curves[idx].clone())
        .collect();
    let mut expected_curves = curve_ids.to_vec();
    expected_curves.sort();
    assert_eq!(sorted_curves, expected_curves);

    let mut ir_stream = ir.clone();
    index.complete_supports(&mut ir_stream, &affected);
    index.complete_pcurves(&mut ir_stream, &affected);

    let mut ir_model = ir;
    super::IntersectionIncidenceIndex::default().complete_from_model(&mut ir_model);
    assert_eq!(
        ir_stream.geometry.procedural_curves,
        ir_model.geometry.procedural_curves
    );

    for (i, procedural) in ir_stream.geometry.procedural_curves.iter().enumerate() {
        let offset = f64::from(u32::try_from(i).unwrap());
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            panic!("expected intersection curve");
        };
        assert_eq!(context.sides()[0].surface, Some(surf_a.clone()));
        assert_eq!(context.sides()[1].surface, Some(surf_b.clone()));
        assert_eq!(
            context.sides()[0].pcurve,
            Some(make_pcurve(offset + 1.0).into())
        );
        assert_eq!(
            context.sides()[1].pcurve,
            Some(make_pcurve(offset + 10.0).into())
        );
    }
}

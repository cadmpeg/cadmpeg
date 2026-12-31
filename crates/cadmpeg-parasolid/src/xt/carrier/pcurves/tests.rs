// SPDX-License-Identifier: Apache-2.0
use super::finite_parameter_sample;

mod tolerant_boundary;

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
use cadmpeg_ir::math::{Point2, Point3};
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
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction: procedural_id.clone(),
            cache: None,
        },
    ));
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
            ),
        )
        .unwrap();
    ir.geometry.coedges.push(Coedge {
        pcurves: vec![PcurveUse::new(pcurve_id.clone())],
        ..Coedge::new(
            coedge_id,
            loop_id.clone(),
            edge_id.clone(),
            CoedgeId::mint("nx:s0:fin#0").expect("identity grammar"),
            Sense::Forward,
        )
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
        ir.geometry.faces.push(Face::new(
            face_id.clone(),
            ShellId::mint("nx:s1:shell#0").expect("identity grammar"),
            completed_surface.clone(),
            Sense::Forward,
            cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
        ));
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
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_id.clone(),
                vertex_id,
            )),
            ..Edge::new(
                edge_id,
                cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(
                    CurveId::mint("nx:s0:intersection-crv#0").expect("identity grammar"),
                )),
            )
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
        drops_interval: false,
        missed_before_completion,
        vertexless_ring: false,
    }];
    let assumed = crate::test_support::with_decode_context(|ctx| {
        let budget = super::GeometryWorkBudget::from_context(ctx, 10_000);
        budget
            .with_workers(1, || {
                super::attach_deferred_fin_pcurves_with_budget(&mut ir, &deferred, &budget, None)
            })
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

/// The pcurve runs once around the ring from a quarter of a turn past the vertex,
/// `aside` away from the curve of the edge.
fn deferred_ring_pcurve(vertexless_ring: bool, aside: f64) -> super::DeferredFinAttachment {
    use cadmpeg_ir::geometry::{
        analytic::CircleCurve, pcurve::CirclePcurve, SolvedCurveGeometry, SolvedSurfaceGeometry,
        SurfaceGeometry,
    };
    const RADIUS: f64 = 3.0;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let model = &mut ir.geometry;
    let coedge = model.coedges[0].clone();
    let face = (model.faces.iter())
        .find(|face| face.loops.contains(&coedge.owner_loop))
        .expect("the coedge face");
    let support = face.surface.clone();
    let surface = (model.surfaces.iter())
        .find(|surface| surface.id == support)
        .expect("the face surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("the cube states planes");
    };
    let origin = plane.origin().get();
    let reference = plane.frame().reference().as_raw();
    let axis = plane.frame().axis().as_raw();
    let edge = (model.edges.iter_mut())
        .find(|edge| edge.id == coedge.edge)
        .expect("the coedge edge");
    let vertex = edge.start().expect("a start vertex").clone();
    let point = (model.vertices.iter())
        .find(|candidate| candidate.id == vertex)
        .map(|vertex| vertex.point.clone());
    let start = (model.points.iter())
        .find(|candidate| Some(&candidate.id) == point.as_ref())
        .expect("the vertex point")
        .position()
        .get();
    let center = Point3::new(
        start.x - RADIUS * reference.x,
        start.y - RADIUS * reference.y,
        start.z - RADIUS * reference.z,
    );
    let curve = CurveId::mint("test:model:curve#ring").expect("identity grammar");
    edge.set_param_range(None);
    edge.set_curve(Some(curve.clone())).expect("a carrier");
    edge.ends = Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex));
    let edge = edge.id.clone();
    model.curves.push(Curve::new(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(center, *axis, *reference, RADIUS).expect("a circle"),
        )),
    ));
    let delta = [
        center.x - origin.x,
        center.y - origin.y,
        center.z - origin.z,
    ];
    let binormal = [
        axis.y * reference.z - axis.z * reference.y,
        axis.z * reference.x - axis.x * reference.z,
        axis.x * reference.y - axis.y * reference.x,
    ];
    let pcurve = PcurveId::mint("test:model:pcurve#deferred").expect("identity grammar");
    model.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(
                    delta[0] * reference.x + delta[1] * reference.y + delta[2] * reference.z,
                    delta[0] * binormal[0] + delta[1] * binormal[1] + delta[2] * binormal[2],
                ),
                Point2::new(0.0, 1.0),
                Point2::new(-1.0, 0.0),
                RADIUS + aside,
            )
            .expect("a circle"),
        ),
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    });
    let turn = Some([0.0, std::f64::consts::TAU]);
    let deferred = [super::DeferredFinPcurve {
        coedge: coedge.id,
        edge,
        support,
        pcurve,
        witness_range: turn,
        use_range: turn,
        drops_interval: false,
        missed_before_completion: false,
        vertexless_ring,
    }];
    crate::test_support::with_decode_context(|ctx| {
        let budget = super::GeometryWorkBudget::from_context(ctx, 10_000);
        budget
            .with_workers(1, || {
                super::attach_deferred_fin_pcurves_with_budget(&mut ir, &deferred, &budget, None)
            })
            .expect("the deferred pass completes")
    })
}

#[test]
fn a_deferred_pcurve_starts_elsewhere_only_on_a_ring_without_a_stored_vertex() {
    assert_eq!(deferred_ring_pcurve(true, 0.0).rejected, 0);
    assert_eq!(deferred_ring_pcurve(false, 0.0).rejected, 1);
    assert_eq!(deferred_ring_pcurve(true, 0.1).rejected, 1);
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
                            ..IntcurveSupportSide::new()
                        },
                        IntcurveSupportSide::new(),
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
        drops_interval: false,
        missed_before_completion: false,
        vertexless_ring: false,
    }];
    let outcome = crate::test_support::with_decode_context(|ctx| {
        let budget = super::GeometryWorkBudget::from_context(ctx, 1);
        budget.exhaust();
        budget
            .with_workers(1, || {
                super::attach_deferred_fin_pcurves_with_budget(&mut ir, &deferred, &budget, None)
            })
            .expect("the deferred pass completes")
    });
    assert_eq!(outcome.assumed, 0);
    assert_eq!(outcome.rejected, 0);
    assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
}

mod analytic_isocurves;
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
        let raises = model
            .with_workers(1, || {
                super::raise_cache_tolerances_within_lane_work(
                    &mut checked,
                    &ledger,
                    &model,
                    super::MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK,
                )
            })
            .expect("the check stays within session limits");
        assert_eq!(raises, super::CacheRaises::default());
        assert_eq!(cache_tolerance(&checked), Some(SERIALIZED));

        let model = GeometryWorkBudget::from_context(ctx, MODEL_WORK);
        let raises = model
            .with_workers(1, || {
                super::raise_cache_tolerances_within_lane_work(&mut ir, &ledger, &model, 1)
            })
            .expect("the check stays within session limits");
        let expected = super::CacheRaises {
            missed: 0,
            unverified: 1,
        };
        assert_eq!(raises, expected);
        assert_eq!(cache_tolerance(&ir), Some(EFFECTIVE));
        assert!(!model.exhausted());
        assert!(model.remaining() >= MODEL_WORK - 1);
    });
}

#[test]
fn a_completed_lane_beside_its_curve_raises_the_cache_tolerance_and_is_counted() {
    use crate::test_support::intersection::{intersection_cube, with_plane_lanes};
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use crate::xt::carrier::support_uv::CompletionLedger;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};

    const EFFECTIVE: f64 = 1.0e-3;
    let mut ir = intersection_cube(1.0, 1.0e-7).expect("the intersection fixture");
    let [mut beside, _] = with_plane_lanes(&mut ir, [true, true]).expect("complete plane lanes");
    for point in &mut beside {
        point.u += 0.5 * EFFECTIVE;
        point.v += 0.5 * EFFECTIVE;
    }
    let context = ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection");
    let Some(PcurveGeometry::Nurbs { nurbs }) = context.sides()[0]
        .pcurve
        .as_ref()
        .map(|lane| &lane.geometry)
    else {
        panic!("the fixture states a NURBS lane");
    };
    let knots = nurbs.knots().as_slice().to_vec();
    let nurbs = PcurveNurbs::from_lanes(1, knots, beside, None, false).expect("a degree-1 lane");
    context.set_unmapped_pcurve(0, Some(PcurveGeometry::Nurbs { nurbs }));
    let ledger = CompletionLedger::default();
    ledger.require(
        &ir.geometry.procedural_curves[0].id,
        FitTolerance::try_new(EFFECTIVE).expect("a fit tolerance"),
    );
    crate::test_support::with_decode_context(|ctx| {
        let model = GeometryWorkBudget::from_context(ctx, 1 << 24);
        let raises = model
            .with_workers(1, || {
                super::raise_cache_tolerances_within_lane_work(
                    &mut ir,
                    &ledger,
                    &model,
                    super::MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK,
                )
            })
            .expect("the check stays within session limits");
        let expected = super::CacheRaises {
            missed: 1,
            unverified: 0,
        };
        assert_eq!(raises, expected);
        let stated = ir.geometry.procedural_curves[0]
            .cache_fit_tolerance()
            .map_or(0.0, FitTolerance::get);
        let measured = 0.5 * EFFECTIVE * std::f64::consts::SQRT_2;
        assert!((stated - measured).abs() < 1.0e-9, "{stated}");
    });
}

#[test]
fn boundary_attempts_rejects_exhausted_forks_and_stops_when_transfers_exhaust() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    crate::test_support::with_decode_context(|ctx| {
        let geometry = super::GeometryWorkBudget::from_context(ctx, 10);
        let transfers = super::WorkBudget::new(10);
        let serial_runs = AtomicUsize::new(0);
        let ctx_addr = std::ptr::from_ref(ctx).addr();
        let mut results = Vec::new();
        super::boundary_attempts(
            &[0usize, 1],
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

        let geometry = super::GeometryWorkBudget::from_context(ctx, 10);
        let transfers = super::WorkBudget::new(5);
        let mut results = Vec::new();
        super::boundary_attempts(
            &[0usize, 1],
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

        let geometry = super::GeometryWorkBudget::from_context(ctx, 10);
        let transfers = super::WorkBudget::new(1);
        transfers.exhaust();
        let mut results = Vec::new();
        super::boundary_attempts(
            &[0usize, 1, 2],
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
    let cyl_a = SurfaceId::mint("nx:s0:surface#0").unwrap();
    let cyl_b = SurfaceId::mint("nx:s0:surface#1").unwrap();
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
    ));
    for id in [&cyl_a, &cyl_b] {
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            )),
        ));
    }
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let task = super::ExactBoundary {
        procedural_index: 0,
        edge_index: 0,
        owner: &curve_id,
        supports: [&cyl_a, &cyl_b],
        endpoints: [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        range: [0.0, std::f64::consts::TAU],
        tolerance: NonNegativeReal::new(1.0e-5).unwrap(),
        tolerant: false,
    };
    cadmpeg_core::decode::test_support::with_decode_context_over(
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
    use crate::xt::emitted::evaluate::finite;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};
    use cadmpeg_ir::AnnotationBuilder;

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
                let uv = finite(cadmpeg_ir::eval::decode::pcurve_uv(
                    ctx,
                    &pcurve.geometry,
                    t,
                ))
                .unwrap()
                .unwrap()
                .get();
                let point = finite(cadmpeg_ir::eval::decode::surface_point(
                    ctx, surf, uv.u, uv.v,
                ))
                .unwrap()
                .unwrap()
                .get();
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
        ir.geometry
            .surfaces
            .push(Surface::new(sid.clone(), plane(Point3::new(0.0, 0.0, z))));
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

        ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Procedural {
                construction: proc_id.clone(),
                cache: Some(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, offset, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            },
        ));
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id,
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::without_discontinuities(
                    [
                        IntcurveSupportSide {
                            surface: Some(surf_a.clone()),
                            ..IntcurveSupportSide::new()
                        },
                        IntcurveSupportSide::new(),
                    ],
                    [0.0, 1.0],
                )
                .unwrap(),
                asm: None,
                cache: None,
            },
        ));
        ir.geometry.faces.push(Face::new(
            face_a.clone(),
            ShellId::mint("nx:s0:shell#0").unwrap(),
            surf_a.clone(),
            Sense::Forward,
            cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_a.clone()]),
        ));
        ir.geometry.faces.push(Face::new(
            face_b.clone(),
            ShellId::mint("nx:s0:shell#0").unwrap(),
            surf_b.clone(),
            Sense::Forward,
            cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_b.clone()]),
        ));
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
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vtx.clone(), vtx)),
            ..Edge::new(
                edge_id.clone(),
                cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(cid.clone())),
            )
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
            pcurves: vec![PcurveUse::new(pcurve_a)],
            ..Coedge::new(
                CoedgeId::mint(format!("nx:s0:fin#a{i}")).unwrap(),
                loop_a,
                edge_id.clone(),
                CoedgeId::mint(format!("nx:s0:fin#b{i}")).unwrap(),
                Sense::Forward,
            )
        });
        ir.geometry.coedges.push(Coedge {
            pcurves: vec![PcurveUse::new(pcurve_b)],
            ..Coedge::new(
                CoedgeId::mint(format!("nx:s0:fin#b{i}")).unwrap(),
                loop_b,
                edge_id,
                CoedgeId::mint(format!("nx:s0:fin#a{i}")).unwrap(),
                Sense::Reversed,
            )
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

#[test]
fn endpoint_contract_allows_coordinate_rounding_noise_and_rejects_real_misses() {
    let start = Point3::new(
        17.046_961_696_986_1,
        -28.243_689_139_042_9,
        -0.321_864_725_452_004,
    );
    let end = Point3::new(
        17.039_903_464_994_5,
        -28.100_107_880_987_6,
        0.018_089_579_403_625_3,
    );
    let exact_tol = 0.008_702_289_521_298_921;

    // A miss caused only by IEEE-754 rounding at world coordinate scale passes.
    let ulp_start = Point3::new(start.x - (exact_tol + 1.0e-15), start.y, start.z);
    assert!(super::pcurve_matches_edge_endpoint_contract(
        [ulp_start, end],
        [start, end],
        exact_tol,
        Some(1.0e-9),
    ));

    // Reversed endpoint ordering with sub-picometer rounding noise also passes.
    assert!(super::pcurve_matches_edge_endpoint_contract(
        [end, ulp_start],
        [start, end],
        exact_tol,
        Some(1.0e-9),
    ));

    // A genuine mismatch well beyond coordinate rounding stays rejected.
    let real_miss = Point3::new(start.x - (exact_tol + 2.0e-8), start.y, start.z);
    assert!(!super::pcurve_matches_edge_endpoint_contract(
        [real_miss, end],
        [start, end],
        exact_tol,
        Some(1.0e-9),
    ));
}

mod fin_endpoint_key_tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::legacy_cache::CacheContract;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::{BlendSurfacePayload, OffsetSurfaceConstruction};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
        SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, LoopId, PcurveId, PointId, ProceduralCurveId,
        ProceduralSurfaceId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, EdgeEnds, Point, Sense, Vertex};

    use super::super::{attach_deferred_fin_pcurves_with_budget, DeferredFinPcurve};
    use crate::xt::carrier::blend::rail_inputs;
    use crate::xt::carrier::geometry_work::{
        GeometryWorkBudget, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK,
    };
    use crate::xt::emitted::replay_solves::{CompactInputKey, KeySink, ReplaySolves};

    fn flat_nurbs_plane_z0() -> NurbsSurface {
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 10.0, 10.0], false);
        let corner = |x, y| Point3::new(x, y, 0.0);
        NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![corner(0.0, 0.0), corner(0.0, 10.0)],
                    vec![corner(10.0, 0.0), corner(10.0, 10.0)],
                ],
            },
            false,
        )
        .unwrap()
    }

    fn blend_fin_fixture(
        spine_z: f64,
        linear_tol: f64,
        spine_side_offset: Option<bool>,
    ) -> (CadIr, Vec<DeferredFinPcurve>, SurfaceId) {
        let mut ir = CadIr::empty();
        ir.tolerances.linear = PositiveLength::new(linear_tol).unwrap();

        let radius = 2.0;
        let base_a = SurfaceId::mint("test:fin:nurbs_base#a").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            base_a.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(flat_nurbs_plane_z0())),
        ));
        let sup0_proc = ProceduralSurfaceId::mint("test:fin:proc#sup0").unwrap();
        let sup0_surf = SurfaceId::mint("test:fin:surf#sup0").unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            sup0_proc.clone(),
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                base_a.clone(),
                FiniteReal::new(0.0).unwrap(),
            )),
            None,
        ));
        ir.geometry.surfaces.push(Surface::new(
            sup0_surf.clone(),
            SurfaceGeometry::Procedural {
                construction: sup0_proc,
                cache: None,
            },
        ));
        let plane_y0 = SurfaceId::mint("test:fin:plane#y0").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            plane_y0.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ));

        let spine_id = CurveId::mint("test:fin:curve#spine").unwrap();
        let spine_line =
            LineCurve::try_new(Point3::new(0.0, 2.0, spine_z), Vector3::new(1.0, 0.0, 0.0))
                .unwrap();
        if let Some(share_base) = spine_side_offset {
            let side_base = if share_base {
                base_a.clone()
            } else {
                let dup = SurfaceId::mint("test:fin:nurbs_base#b").unwrap();
                ir.geometry.surfaces.push(Surface::new(
                    dup.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(flat_nurbs_plane_z0())),
                ));
                dup
            };
            let off_proc = ProceduralSurfaceId::mint("test:fin:proc#offset").unwrap();
            let off_surf = SurfaceId::mint("test:fin:surf#offset").unwrap();
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                off_proc.clone(),
                ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                    side_base,
                    FiniteReal::new(radius).unwrap(),
                )),
                None,
            ));
            ir.geometry.surfaces.push(Surface::new(
                off_surf.clone(),
                SurfaceGeometry::Procedural {
                    construction: off_proc,
                    cache: None,
                },
            ));
            let spine_proc = ProceduralCurveId::mint("test:fin:proc#spine").unwrap();
            let side_pcurve = SupportPcurve {
                geometry: PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(0.0, 2.0), Point2::new(1.0, 0.0)).unwrap(),
                ),
                parameter_range: None,
            };
            let context = IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: Some(off_surf),
                        pcurve: Some(side_pcurve),
                        ..IntcurveSupportSide::new()
                    },
                    IntcurveSupportSide::new(),
                ],
                [1.0, 5.0],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap();
            ir.geometry.procedural_curves.push(ProceduralCurve::new(
                spine_proc.clone(),
                ProceduralCurveDefinition::Intersection {
                    context,
                    asm: None,
                    cache: None,
                },
            ));
            ir.geometry.curves.push(Curve::new(
                spine_id.clone(),
                CurveGeometry::Procedural {
                    construction: spine_proc,
                    cache: Some(SolvedCurveGeometry::Line(spine_line)),
                },
            ));
        } else {
            ir.geometry.curves.push(Curve::new(
                spine_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(spine_line)),
            ));
        }

        let blend_proc = ProceduralSurfaceId::mint("test:fin:proc#blend").unwrap();
        let blend_surf = SurfaceId::mint("test:fin:surf#blend").unwrap();
        let payload = BlendSurfacePayload::try_new(
            [
                Some(BlendSupport {
                    surface: sup0_surf,
                    reversed: false,
                }),
                Some(BlendSupport {
                    surface: plane_y0,
                    reversed: false,
                }),
            ],
            Some(spine_id),
            BlendRadiusLaw::Constant {
                signed_radius: Length::new(-radius).unwrap(),
            },
            BlendCrossSection::Circular,
            CacheContract::from_form(None),
        )
        .unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            blend_proc.clone(),
            ProceduralSurfaceDefinition::Blend(payload),
            None,
        ));
        ir.geometry.surfaces.push(Surface::new(
            blend_surf.clone(),
            SurfaceGeometry::Procedural {
                construction: blend_proc,
                cache: None,
            },
        ));

        let half = 2.0 - std::f64::consts::SQRT_2;
        let p0 = PointId::mint("test:fin:pt#0").unwrap();
        let p1 = PointId::mint("test:fin:pt#1").unwrap();
        ir.geometry.points.push(Point::new(
            p0.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, half, half)).unwrap(),
            None,
        ));
        ir.geometry.points.push(Point::new(
            p1.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(5.0, half, half)).unwrap(),
            None,
        ));
        let v0 = VertexId::mint("test:fin:v#0").unwrap();
        let v1 = VertexId::mint("test:fin:v#1").unwrap();
        ir.geometry.vertices.push(Vertex {
            tolerance: Some(PositiveLength::new(1.0e-2).unwrap()),
            ..Vertex::new(v0.clone(), p0)
        });
        ir.geometry.vertices.push(Vertex {
            tolerance: Some(PositiveLength::new(1.0e-2).unwrap()),
            ..Vertex::new(v1.clone(), p1)
        });
        let edge_id = EdgeId::mint("test:fin:edge#0").unwrap();
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds { start: v0, end: v1 }),
            tolerance: Some(PositiveLength::new(1.0e-2).unwrap()),
            ..Edge::new(edge_id.clone(), EdgeCarrier::Free)
        });
        let coedge_id = CoedgeId::mint("test:fin:coedge#0").unwrap();
        ir.geometry.coedges.push(Coedge::new(
            coedge_id.clone(),
            LoopId::mint("test:fin:loop#0").unwrap(),
            edge_id.clone(),
            coedge_id.clone(),
            Sense::Forward,
        ));
        let pcurve_id = PcurveId::mint("test:fin:pcurve#0").unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(1.0, 0.5), Point2::new(1.0, 0.0)).unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        let deferred = vec![DeferredFinPcurve {
            coedge: coedge_id,
            edge: edge_id,
            support: blend_surf.clone(),
            pcurve: pcurve_id,
            witness_range: Some([0.0, 4.0]),
            use_range: Some([0.0, 4.0]),
            drops_interval: false,
            missed_before_completion: true,
            vertexless_ring: false,
        }];
        (ir, deferred, blend_surf)
    }

    fn fin_key(
        ir: &CadIr,
        deferred: &[DeferredFinPcurve],
        blend_surf: &SurfaceId,
    ) -> CompactInputKey {
        let index = ModelIndex::new_model_only(ir);
        let settled = rail_inputs::Samples::with_hasher(std::hash::BuildHasherDefault::default());
        let mut key = rail_inputs::support_compact_key(&index, &settled, blend_surf).unwrap();
        let pcurve = index
            .pcurves(
                deferred[0].pcurve.as_str(),
                cadmpeg_ir::index::StandardIndex,
            )
            .unwrap();
        key.pcurve(&pcurve.geometry).unwrap();
        key.add([1].into_iter()).unwrap();
        key.numbers(&deferred[0].witness_range.unwrap()).unwrap();
        key
    }

    fn run_fin(
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        deferred: &[DeferredFinPcurve],
        solves: Option<&ReplaySolves>,
    ) -> (usize, usize, usize) {
        let budget = GeometryWorkBudget::from_context(ctx, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
        let outcome = budget
            .with_workers(1, || {
                attach_deferred_fin_pcurves_with_budget(ir, deferred, &budget, solves)
            })
            .unwrap();
        (
            ir.geometry.coedges[0].pcurves.len(),
            outcome.assumed,
            outcome.rejected,
        )
    }

    #[test]
    fn fin_endpoints_tolerance_straddle_separates_key_across_marks() {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

        let (wide_ir, wide_def, wide_blend) = blend_fin_fixture(2.0005, 0.001, None);
        let (tight_ir, tight_def, tight_blend) = blend_fin_fixture(2.0005, 0.0001, None);
        assert_ne!(
            fin_key(&wide_ir, &wide_def, &wide_blend),
            fin_key(&tight_ir, &tight_def, &tight_blend),
            "support_compact_key must include ir.tolerances.linear"
        );

        assert_eq!(
            run_fin(&ctx, &mut wide_ir.clone(), &wide_def, None),
            (1, 0, 0)
        );
        assert_eq!(
            run_fin(&ctx, &mut tight_ir.clone(), &tight_def, None),
            (0, 0, 1)
        );

        let solves_a = ReplaySolves::default();
        assert_eq!(
            run_fin(&ctx, &mut wide_ir.clone(), &wide_def, Some(&solves_a)),
            (1, 0, 0)
        );
        solves_a.next_state();
        assert_eq!(
            run_fin(&ctx, &mut tight_ir.clone(), &tight_def, Some(&solves_a)),
            (0, 0, 1)
        );

        let solves_b = ReplaySolves::default();
        assert_eq!(
            run_fin(&ctx, &mut tight_ir.clone(), &tight_def, Some(&solves_b)),
            (0, 0, 1)
        );
        solves_b.next_state();
        assert_eq!(
            run_fin(&ctx, &mut wide_ir.clone(), &wide_def, Some(&solves_b)),
            (1, 0, 0)
        );
    }

    #[test]
    fn fin_endpoints_shared_vs_duplicated_nurbs_support_bases_separate_keys() {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);

        let (shared_ir, shared_def, shared_blend) = blend_fin_fixture(2.001, 1.0e-6, Some(true));
        let (dup_ir, dup_def, dup_blend) = blend_fin_fixture(2.001, 1.0e-6, Some(false));
        assert_ne!(
            fin_key(&shared_ir, &shared_def, &shared_blend),
            fin_key(&dup_ir, &dup_def, &dup_blend),
            "support_compact_key must distinguish shared vs duplicated NURBS base SurfaceIds"
        );

        assert_eq!(
            run_fin(&ctx, &mut shared_ir.clone(), &shared_def, None),
            (1, 0, 0)
        );
        assert_eq!(
            run_fin(&ctx, &mut dup_ir.clone(), &dup_def, None),
            (0, 0, 1)
        );

        let solves_a = ReplaySolves::default();
        assert_eq!(
            run_fin(&ctx, &mut shared_ir.clone(), &shared_def, Some(&solves_a)),
            (1, 0, 0)
        );
        solves_a.next_state();
        assert_eq!(
            run_fin(&ctx, &mut dup_ir.clone(), &dup_def, Some(&solves_a)),
            (0, 0, 1)
        );

        let solves_b = ReplaySolves::default();
        assert_eq!(
            run_fin(&ctx, &mut dup_ir.clone(), &dup_def, Some(&solves_b)),
            (0, 0, 1)
        );
        solves_b.next_state();
        assert_eq!(
            run_fin(&ctx, &mut shared_ir.clone(), &shared_def, Some(&solves_b)),
            (1, 0, 0)
        );
    }
    #[test]
    fn fin_endpoints_defer_negative_none_on_exhausted_budget_and_replay_traces() {
        use crate::xt::emitted::replay_solves::MemoHit;
        use cadmpeg_core::decode::ResourceLimits;

        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let solves = ReplaySolves::default();
        let workers = cadmpeg_core::parallelism().clamp(1, 4);
        let shallow_policy = DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: 0,
                ..ResourceLimits::default()
            },
        };

        // 1. Exhausted geometry_budget must NOT publish negative Ok(None) into
        //    fin_endpoints via attach_deferred_fin_pcurves_with_budget.
        let (miss_ir, miss_def, miss_blend) = blend_fin_fixture(50.0, 0.001, None);
        let miss_key = fin_key(&miss_ir, &miss_def, &miss_blend);
        let exhausted_budget =
            GeometryWorkBudget::from_context(&ctx, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
        exhausted_budget.exhaust();
        let exhausted_outcome = exhausted_budget
            .with_workers(workers, || {
                attach_deferred_fin_pcurves_with_budget(
                    &mut miss_ir.clone(),
                    &miss_def,
                    &exhausted_budget,
                    Some(&solves),
                )
            })
            .unwrap();
        assert_eq!(exhausted_outcome.rejected, 1);
        solves.next_state();
        assert!(
            solves.lookup_fin_endpoint(&ctx, &miss_key).is_none(),
            "exhausted budget must not leak negative Ok(None) into fin_endpoints"
        );

        // 2. Committed non-exhausted Ok(None) IS published and replays its trace.
        let miss_budget =
            GeometryWorkBudget::from_context(&ctx, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
        let miss_outcome = miss_budget
            .with_workers(workers, || {
                attach_deferred_fin_pcurves_with_budget(
                    &mut miss_ir.clone(),
                    &miss_def,
                    &miss_budget,
                    Some(&solves),
                )
            })
            .unwrap();
        assert!(!miss_budget.exhausted());
        assert_eq!(miss_outcome.rejected, 1);
        solves.next_state();
        assert!(
            matches!(
                solves.lookup_fin_endpoint(&ctx, &miss_key),
                Some(MemoHit(None))
            ),
            "committed non-exhausted Ok(None) should hit for a generous context"
        );
        let shallow_none = DecodeContext::new(&arena, &shallow_policy, DecodeDepth::Design);
        assert!(
            solves
                .lookup_fin_endpoint(&shallow_none, &miss_key)
                .is_none(),
            "cached Ok(None) must replay its committed trace and reject shallow recursion limit"
        );

        // 3. Committed Some([p0, p1]) IS published and replays its trace.
        let (ir, deferred, blend) = blend_fin_fixture(2.0005, 0.001, None);
        let key = fin_key(&ir, &deferred, &blend);
        let mut full_ir = ir;
        let full_budget =
            GeometryWorkBudget::from_context(&ctx, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
        let full_outcome = full_budget
            .with_workers(workers, || {
                attach_deferred_fin_pcurves_with_budget(
                    &mut full_ir,
                    &deferred,
                    &full_budget,
                    Some(&solves),
                )
            })
            .unwrap();
        assert_eq!(full_ir.geometry.coedges[0].pcurves.len(), 1);
        assert_eq!((full_outcome.assumed, full_outcome.rejected), (0, 0));
        solves.next_state();
        assert!(matches!(
            solves.lookup_fin_endpoint(&ctx, &key),
            Some(MemoHit(Some(_)))
        ));
        let shallow_some = DecodeContext::new(&arena, &shallow_policy, DecodeDepth::Design);
        assert!(
            solves.lookup_fin_endpoint(&shallow_some, &key).is_none(),
            "lookup_fin_endpoint must replay committed trace and reject shallow recursion limit"
        );
    }
}

#[test]
fn boundary_curve_speed_bound_respects_reversed_torus_frame() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, NonZeroLength, OrthonormalFrame3, PositiveLength};

    use crate::xt::carrier::geometry_work::GeometryWorkBudget;

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let budget = GeometryWorkBudget::from_context(&ctx, 1024);

    let speed_at = |reversed: bool, v: f64, du: f64| {
        let mut ir = CadIr::empty();
        let id = SurfaceId::mint("test:torus:speed#0").unwrap();
        let torus = TorusSurface::with_parameter_frame_reversed(
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0))
                .unwrap(),
            PositiveLength::new(10.0).unwrap(),
            NonZeroLength::from(PositiveLength::new(2.0).unwrap()),
            reversed,
        );
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)),
        ));
        let index = ModelIndex::new_model_only(&ir);
        let pcurve = PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, v), Point2::new(du, 0.0)).unwrap(),
        );
        super::boundary_curve_speed_bound_with_index(&index, &id, &pcurve, &budget)
            .unwrap()
            .unwrap()
    };

    let pi = std::f64::consts::PI;
    let du = 1.5;
    assert!((speed_at(true, pi, du) - 12.0 * du).abs() < 1.0e-12);
    assert!((speed_at(false, pi, du) - 8.0 * du).abs() < 1.0e-12);
    assert!((speed_at(true, 0.0, du) - 8.0 * du).abs() < 1.0e-12);
    assert!((speed_at(false, 0.0, du) - 12.0 * du).abs() < 1.0e-12);
}

#[test]
fn a_corner_of_the_source_between_the_transfer_samples_is_in_the_transferred_pcurve() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;

    let surface = |name: &str| {
        let id = SurfaceId::mint(format!("test:transfer-corner:surface#{name}"))
            .expect("identity grammar");
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        (
            id.clone(),
            Surface::new(
                id,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
            ),
        )
    };
    let mut ir = CadIr::empty();
    let (source, plane) = surface("1");
    ir.geometry.surfaces.push(plane);
    let (target, plane) = surface("2");
    ir.geometry.surfaces.push(plane);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let curve = CurveId::mint("test:transfer-corner:curve#1").expect("identity grammar");
    // The corner stands between the parameters 9 and 10 that the samples of
    // the segment from 8 to 12 read.
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 9.3, 9.5, 9.7, 64.0, 64.0],
            [(0.0, 0.0), (9.3, 0.0), (9.5, 5.0), (9.7, 0.0), (64.0, 0.0)]
                .map(|(u, v)| Point2::new(u, v))
                .to_vec(),
            None,
            false,
        )
        .expect("pcurve"),
    };
    let corner = crate::test_support::with_decode_context(|ctx| {
        let geometry = super::GeometryWorkBudget::from_context(ctx, 1 << 20);
        let transfers = super::WorkBudget::new(1 << 16);
        let grids = super::BlendGrids::new();
        let transferred = super::transfer_intersection_pcurve(
            &index,
            &super::PcurveTransfer {
                curve: &curve,
                source_surface: &source,
                source_pcurve: &pcurve,
                target_surface: &target,
                parameter_range: [0.0, 64.0],
                tolerance: 1.0e-6,
            },
            &transfers,
            &geometry,
            &mut super::LaneGrids::new(&grids),
        )
        .expect("within budget")
        .expect("transferred");
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &transferred, 9.5)
            .expect("point")
            .get()
    });
    assert!((corner.v - 5.0).abs() < 1.0e-6, "{corner:?}");
}

#[test]
fn a_corner_that_leaves_the_target_surface_keeps_the_transferred_pcurve() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;

    let surface = |name: &str, normal| {
        let id = SurfaceId::mint(format!("test:transfer-leaves:surface#{name}"))
            .expect("identity grammar");
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            normal,
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        (
            id.clone(),
            Surface::new(
                id,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
            ),
        )
    };
    // The planes meet in the x axis, which is `v = 0` of both.
    let mut ir = CadIr::empty();
    let (source, plane) = surface("1", Vector3::new(0.0, 1.0, 0.0));
    ir.geometry.surfaces.push(plane);
    let (target, plane) = surface("2", Vector3::new(0.0, 0.0, 1.0));
    ir.geometry.surfaces.push(plane);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let curve = CurveId::mint("test:transfer-leaves:curve#1").expect("identity grammar");
    // The source leaves the target surface at its knot 9.5, which no uniform
    // sample reads.
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 9.3, 9.5, 9.7, 64.0, 64.0],
            [(0.0, 0.0), (9.3, 0.0), (9.5, 5.0), (9.7, 0.0), (64.0, 0.0)]
                .map(|(u, v)| Point2::new(u, v))
                .to_vec(),
            None,
            false,
        )
        .expect("pcurve"),
    };
    let point = crate::test_support::with_decode_context(|ctx| {
        let geometry = super::GeometryWorkBudget::from_context(ctx, 1 << 20);
        let transfers = super::WorkBudget::new(1 << 16);
        let grids = super::BlendGrids::new();
        let transferred = super::transfer_intersection_pcurve(
            &index,
            &super::PcurveTransfer {
                curve: &curve,
                source_surface: &source,
                source_pcurve: &pcurve,
                target_surface: &target,
                parameter_range: [0.0, 64.0],
                tolerance: 1.0e-6,
            },
            &transfers,
            &geometry,
            &mut super::LaneGrids::new(&grids),
        )
        .expect("within budget")
        .expect("transferred");
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &transferred, 9.5)
            .expect("point")
            .get()
    });
    assert!(
        (point.u - 9.5).abs() < 1.0e-6 && point.v.abs() < 1.0e-6,
        "{point:?}"
    );
}

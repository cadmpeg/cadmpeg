// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the departure a completed intersection pcurve states.

use super::super::super::geometry_work::GeometryWorkBudget;
use super::super::{completed_pcurve_departure, measure_departures, MatchedPcurve};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// The distance of the pcurve below from the line: its image on the floor
/// runs parallel to the line at this distance.
const OFFSET: f64 = 0.03;
const EPS_DISTANCE: f64 = 1.0e-9;

#[test]
fn a_completed_pcurve_states_its_distance_from_its_edge_curve() {
    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface, curve) = floor_and_line();
        let pcurve = parallel_line();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, 100_000);
        let departure = completed_pcurve_departure(
            &index,
            (&curve, &surface),
            &pcurve,
            ([0.0, 10.0], false),
            &budget,
        )
        .unwrap()
        .unwrap();
        assert!((departure - OFFSET).abs() <= EPS_DISTANCE, "{departure}");
    });
}

/// The height of the lane ends above the line, outside the edge interval.
const LANE_END_HEIGHT: f64 = 5.0;

#[test]
fn a_completed_pcurve_on_an_edge_interval_states_its_distance_over_that_interval() {
    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface, curve) = floor_and_line();
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                1,
                vec![0.0, 0.0, 2.0, 8.0, 10.0, 10.0],
                PcurveNurbsPoles::Polynomial {
                    points: vec![
                        Point2::new(0.0, LANE_END_HEIGHT),
                        Point2::new(2.0, OFFSET),
                        Point2::new(8.0, OFFSET),
                        Point2::new(10.0, LANE_END_HEIGHT),
                    ],
                },
                false,
            )
            .unwrap(),
        };
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, 100_000);
        let departure = |range, edge_interval| {
            completed_pcurve_departure(
                &index,
                (&curve, &surface),
                &pcurve,
                (range, edge_interval),
                &budget,
            )
            .unwrap()
            .unwrap()
        };
        let lane = departure([0.0, 10.0], false);
        assert!((lane - LANE_END_HEIGHT).abs() <= EPS_DISTANCE, "{lane}");
        let edge = departure([2.0, 8.0], true);
        assert!((edge - OFFSET).abs() <= EPS_DISTANCE, "{edge}");
    });
}

/// The floor plane and the line along its `u` axis.
fn floor_and_line() -> (CadIr, SurfaceId, CurveId) {
    let surface = SurfaceId::mint("test:model:entity#synthetic:floor").unwrap();
    let curve = CurveId::mint("test:model:entity#synthetic:line").unwrap();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    });
    (ir, surface, curve)
}

fn parallel_line() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 10.0, 10.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![Point2::new(0.0, OFFSET), Point2::new(10.0, OFFSET)],
            },
            false,
        )
        .unwrap(),
    }
}

#[test]
fn ordered_departures_resume_a_missing_support_and_replay_a_late_refusal() {
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::geometry::PlacedSurface;
    use cadmpeg_ir::ids::CoedgeId;
    use cadmpeg_ir::transform::Transform;

    let (mut ir, floor, curve) = floor_and_line();
    let placed = SurfaceId::mint("test:model:entity#placed").unwrap();
    let basis = ir.geometry.surfaces[0].geometry.solved().unwrap().clone();
    ir.geometry.surfaces.push(Surface {
        id: placed.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(basis), Transform::identity()).unwrap(),
        )),
        source_object: None,
    });
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let pcurve = parallel_line();
    let direct = (curve.clone(), floor);
    let missing = (
        curve.clone(),
        SurfaceId::mint("test:model:entity#missing").unwrap(),
    );
    let nested = (curve, placed);
    let run = |workers, refuse| {
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &[],
            // The model lookup and the plane use two frames. A placement adds a third.
            |policy| policy.limits.max_recursion_depth = 2,
            |ctx| {
                let budget = GeometryWorkBudget::from_context(ctx, 1);
                let coedges: Vec<CoedgeId> = (0..5)
                    .map(|ordinal| {
                        CoedgeId::mint(format!("test:model:entity#use-{ordinal}")).unwrap()
                    })
                    .collect();
                let mut statements = [
                    &direct,
                    &missing,
                    &direct,
                    if refuse { &nested } else { &direct },
                    &direct,
                ]
                .into_iter()
                .enumerate()
                .map(|(ordinal, ids)| MatchedPcurve {
                    coedge: &coedges[ordinal],
                    source_index: 0,
                    curve: &ids.0,
                    surface: &ids.1,
                    geometry: &pcurve,
                    interval: [0.0, 10.0],
                    trimmed: false,
                    ends: Some([
                        Point3::new(0.0, OFFSET, 0.0),
                        Point3::new(10.0, OFFSET, 0.0),
                    ]),
                    edge_endpoints: [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                    edge_tolerance: None,
                    raised: Some(1.0),
                    departure: None,
                })
                .collect::<Vec<_>>();
                let result = measure_departures(
                    &index,
                    &budget,
                    &mut statements,
                    Schedule {
                        workers,
                        serial_span: std::time::Duration::ZERO,
                    },
                    (workers > 1).then(std::time::Instant::now),
                );
                assert_eq!(budget.remaining(), 1);
                result.map(|()| {
                    statements
                        .into_iter()
                        .map(|s| s.departure)
                        .collect::<Vec<_>>()
                })
            },
        )
    };
    for workers in [1, 3] {
        let results = run(workers, false).unwrap();
        assert!(results[1].is_none());
        for i in [0, 2, 3, 4] {
            assert!((results[i].unwrap() - OFFSET).abs() < EPS_DISTANCE);
        }
    }
    let refusal = run(1, true).unwrap_err();
    assert_eq!(
        refusal.dimension,
        cadmpeg_core::decode::ResourceDimension::RecursionDepth
    );
    assert_eq!(run(3, true).unwrap_err(), refusal);
}

/// The radius of the blend below.
const BLEND_RADIUS: f64 = 2.0;
/// The distance at which a lifted rail sample counts as on its edge curve.
const EPS_RAIL: f64 = 1.0e-6;

/// A blend of radius [`BLEND_RADIUS`] between the planes x = 0 (first
/// support, offset side reversed) and y = 0 on the spine x = y = 2 along +z,
/// and the line x = 0, y = 2 along +z where the blend touches x = 0.
fn blend_and_rail() -> (CadIr, SurfaceId, CurveId) {
    use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
    use cadmpeg_ir::geometry::legacy_cache::CacheContract;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::ProceduralSurfaceId;

    let id = |name: &str| format!("test:model:entity#synthetic:{name}");
    let plane = |name: &str, normal: Vector3| Surface {
        id: SurfaceId::mint(id(name)).unwrap(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )),
        source_object: None,
    };
    let line = |name: &str, origin: Point3| Curve {
        id: CurveId::mint(id(name)).unwrap(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(origin, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
    };
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        plane("first-plane", Vector3::new(1.0, 0.0, 0.0)),
        plane("second-plane", Vector3::new(0.0, 1.0, 0.0)),
    ]);
    ir.geometry.curves.extend([
        line("spine", Point3::new(BLEND_RADIUS, BLEND_RADIUS, 0.0)),
        line("first-rail", Point3::new(0.0, BLEND_RADIUS, 0.0)),
    ]);
    let construction = ProceduralSurfaceId::mint(id("blend-construction")).unwrap();
    let blend = SurfaceId::mint(id("blend")).unwrap();
    ir.geometry.surfaces.push(Surface {
        id: blend.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let support = |name: &str, reversed| {
        Some(BlendSupport {
            surface: SurfaceId::mint(id(name)).unwrap(),
            reversed,
        })
    };
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(
            BlendSurfacePayload::try_new(
                [support("first-plane", true), support("second-plane", false)],
                Some(CurveId::mint(id("spine")).unwrap()),
                BlendRadiusLaw::constant(-BLEND_RADIUS).unwrap(),
                BlendCrossSection::Circular,
                CacheContract::from_form(None),
            )
            .unwrap(),
        ),
        None,
    ));
    (ir, blend, CurveId::mint(id("first-rail")).unwrap())
}

/// The degree-one pcurve from `(0, s)` to `(1, s)`.
fn section_line(s: f64) -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![Point2::new(0.0, s), Point2::new(1.0, s)],
            },
            false,
        )
        .unwrap(),
    }
}

#[test]
fn departures_on_a_blend_measured_on_forks_are_those_measured_in_order() {
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::ids::CoedgeId;

    let (ir, blend, rail) = blend_and_rail();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let ids = (rail, blend);
    let lanes = [section_line(1.0), section_line(0.0)];
    let run = |workers| {
        crate::test_support::with_decode_context(|ctx| {
            let budget = GeometryWorkBudget::from_context(ctx, 1);
            let coedges: Vec<CoedgeId> = (0..24)
                .map(|ordinal| CoedgeId::mint(format!("test:model:entity#use-{ordinal}")).unwrap())
                .collect();
            let mut statements = (0..24)
                .map(|ordinal| {
                    let trimmed = ordinal % 4 >= 2;
                    MatchedPcurve {
                        coedge: &coedges[ordinal],
                        source_index: 0,
                        curve: &ids.0,
                        surface: &ids.1,
                        geometry: &lanes[ordinal % 2],
                        interval: if trimmed { [0.25, 0.75] } else { [0.0, 1.0] },
                        trimmed,
                        ends: (!trimmed).then_some([
                            Point3::new(0.0, BLEND_RADIUS, 0.0),
                            Point3::new(0.0, BLEND_RADIUS, 1.0),
                        ]),
                        edge_endpoints: [
                            Point3::new(0.0, BLEND_RADIUS, 0.0),
                            Point3::new(0.0, BLEND_RADIUS, 1.0),
                        ],
                        edge_tolerance: None,
                        raised: Some(1.0),
                        departure: None,
                    }
                })
                .collect::<Vec<_>>();
            measure_departures(
                &index,
                &budget,
                &mut statements,
                Schedule {
                    workers,
                    serial_span: std::time::Duration::ZERO,
                },
                (workers > 1).then(std::time::Instant::now),
            )
            .unwrap();
            assert_eq!(budget.remaining(), 1);
            statements
                .into_iter()
                .map(|statement| (statement.ends, statement.departure))
                .collect::<Vec<_>>()
        })
    };
    let in_order = run(1);
    // One lane runs on the rail line; the other on the rail on y = 0, at
    // the distance between the two rails.
    let rails = [0.0, BLEND_RADIUS * std::f64::consts::SQRT_2];
    let departure = |ordinal: usize| in_order[ordinal].1.expect("a rail of the blend evaluates");
    for (ordinal, (ends, _)) in in_order.iter().enumerate() {
        assert!(ends.is_some(), "{ordinal}");
        let lane = departure(ordinal % 2);
        assert!(
            rails.iter().any(|rail| (lane - rail).abs() <= EPS_RAIL),
            "{ordinal}: {lane}"
        );
        assert!((departure(ordinal) - lane).abs() <= EPS_RAIL, "{ordinal}");
    }
    assert!((departure(0) - departure(1)).abs() >= BLEND_RADIUS);
    let bits = |results: &[(Option<[Point3; 2]>, Option<f64>)]| {
        results
            .iter()
            .map(|(ends, departure)| {
                (
                    ends.map(|ends| ends.map(|end| [end.x, end.y, end.z].map(f64::to_bits))),
                    departure.map(f64::to_bits),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&run(4)), bits(&in_order));
}

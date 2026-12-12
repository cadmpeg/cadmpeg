// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the rail order in which an uncached blend states its
//! supports.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::{CacheContract, LegacyCache};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralCurveId, ProceduralSurfaceId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

/// The blend radius.
const RADIUS: f64 = 2.0;

macro_rules! id {
    ($kind:ty, $name:expr) => {
        <$kind>::mint(format!("test:model:entity#synthetic:{}", $name)).expect("identity grammar")
    };
}

/// A blend of radius 2 between the planes x = 0 (first support) and y = 0
/// (second support) on the centre line x = y = 2 running along
/// `spine_direction`, with one face whose edge joins the two contacts at
/// z = 1. The first support's offset side is reversed.
fn blend_between_planes(spine_direction: Vector3) -> CadIr {
    let mut ir = CadIr::empty();
    let plane = |name: &str, normal: Vector3| Surface {
        id: id!(SurfaceId, name),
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
    ir.geometry.surfaces.extend([
        plane("first-plane", Vector3::new(1.0, 0.0, 0.0)),
        plane("second-plane", Vector3::new(0.0, 1.0, 0.0)),
    ]);
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id!(CurveId, "spine"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(RADIUS, RADIUS, 0.0), spine_direction).unwrap(),
        )),
        source_object: None,
    });
    let construction = id!(ProceduralSurfaceId, "blend-construction");
    ir.geometry.surfaces.push(Surface {
        id: id!(SurfaceId, "blend"),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(
            BlendSurfacePayload::try_new(
                [
                    Some(BlendSupport {
                        surface: id!(SurfaceId, "first-plane"),
                        reversed: true,
                    }),
                    Some(BlendSupport {
                        surface: id!(SurfaceId, "second-plane"),
                        reversed: false,
                    }),
                ],
                Some(id!(CurveId, "spine")),
                BlendRadiusLaw::constant(-RADIUS).unwrap(),
                BlendCrossSection::Circular,
                CacheContract::from_form(None),
            )
            .unwrap(),
        ),
        None,
    ));
    for (name, position) in [
        ("first-contact", Point3::new(0.0, RADIUS, 1.0)),
        ("second-contact", Point3::new(RADIUS, 0.0, 1.0)),
    ] {
        ir.geometry.points.push(Point::new(
            id!(PointId, name),
            FinitePoint3::new(position).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id!(VertexId, name),
            point: id!(PointId, name),
            tolerance: None,
        });
    }
    ir.geometry.edges.push(Edge {
        id: id!(EdgeId, "section"),
        carrier: EdgeCarrier::unbounded(None),
        ends: Some(EdgeEnds::new(
            id!(VertexId, "first-contact"),
            id!(VertexId, "second-contact"),
        )),
        tolerance: None,
    });
    ir.geometry.coedges.push(Coedge {
        id: id!(CoedgeId, "section-use"),
        owner_loop: id!(LoopId, "loop"),
        edge: id!(EdgeId, "section"),
        radial_next: id!(CoedgeId, "section-use"),
        sense: Sense::Forward,
        pcurves: Vec::new(),
        use_curve: None,
    });
    ir.geometry.loops.push(Loop {
        id: id!(LoopId, "loop"),
        face: id!(FaceId, "face"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![id!(CoedgeId, "section-use")], Vec::new()).unwrap(),
        ),
    });
    ir.geometry.faces.push(Face {
        id: id!(FaceId, "face"),
        shell: id!(ShellId, "shell"),
        surface: id!(SurfaceId, "blend"),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![id!(LoopId, "loop")]),
        name: None,
        color: None,
        tolerance: None,
    });
    ir
}

fn blend(ir: &CadIr) -> &BlendSurfacePayload {
    match ir.geometry.procedural_surfaces[0].definition() {
        ProceduralSurfaceDefinition::Blend(payload) => payload,
        _ => panic!("the fixture's construction is a blend"),
    }
}

#[test]
fn a_blend_whose_first_rail_is_on_its_second_support_states_that_support_first() {
    crate::test_support::with_decode_context(|ctx| {
        // From the ball centre, the contact on x = 0 lies along -x and the
        // contact on y = 0 along -y; (-x) × (-y) = +z, so on a spine along
        // +z the s = 0 rail is on the second support.
        let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
        let reordered = super::super::state_blend_supports_in_rail_order(
            ctx,
            &mut ir,
            &super::super::CompletedRailOrders::default(),
        )
        .unwrap();
        assert_eq!(reordered, 1);
        let payload = blend(&ir);
        let [Some(first), Some(second)] = payload.supports() else {
            panic!("both supports stay bound");
        };
        assert_eq!(first.surface, id!(SurfaceId, "second-plane"));
        assert!(!first.reversed);
        assert_eq!(second.surface, id!(SurfaceId, "first-plane"));
        assert!(second.reversed);
        assert_eq!(payload.radius(), &BlendRadiusLaw::constant(RADIUS).unwrap());
        let again = super::super::state_blend_supports_in_rail_order(
            ctx,
            &mut ir,
            &super::super::CompletedRailOrders::default(),
        )
        .unwrap();
        assert_eq!(again, 0);
    });
}

#[test]
fn a_blend_whose_first_rail_is_on_its_first_support_keeps_its_order() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, -1.0));
        let before = blend(&ir).clone();
        let reordered = super::super::state_blend_supports_in_rail_order(
            ctx,
            &mut ir,
            &super::super::CompletedRailOrders::default(),
        )
        .unwrap();
        assert_eq!(reordered, 0);
        assert_eq!(blend(&ir), &before);
    });
}

#[test]
fn every_lane_of_a_blend_takes_its_settled_rail_order() {
    crate::test_support::with_decode_context(|ctx| {
        // The s = 0 rail is on the second support, so the first support's
        // rail is at s = 1.
        let ir = blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let surface = id!(SurfaceId, "blend");
        let boundary = |budget: &super::super::GeometryWorkBudget<'_>| {
            super::super::blend_support_section_boundary_with_index_and_budget(
                &index, &surface, 0, 1.0, budget,
            )
            .unwrap()
        };
        let unevaluated = super::super::GeometryWorkBudget::from_context(ctx, 0);
        let evaluated = super::super::GeometryWorkBudget::from_context(
            ctx,
            super::super::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        assert_eq!(boundary(&unevaluated), 1.0);
        assert_eq!(boundary(&evaluated), 1.0);
        assert!(unevaluated.take_blend_section_orders_assumed().is_empty());
    });
}

/// A blend of radius 2 on the centre line x = y = 2 along +z between the
/// plane x = 0 (first support) and the support pair of the planes y = 0 and
/// x = 2, whose common edge is the line x = 2, y = 0.
fn blend_on_a_support_pair() -> CadIr {
    let mut ir = CadIr::empty();
    let plane = |name: &str, origin: Point3, normal: Vector3| Surface {
        id: id!(SurfaceId, name),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(origin, normal, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
        source_object: None,
    };
    ir.geometry.surfaces.extend([
        plane(
            "first-plane",
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        plane(
            "floor",
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ),
        plane(
            "wall",
            Point3::new(RADIUS, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
    ]);
    let line = |name: &str, origin: Point3| Curve {
        parameter_range: None,
        id: id!(CurveId, name),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(origin, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
        source_object: None,
    };
    ir.geometry.curves.extend([
        line("spine", Point3::new(RADIUS, RADIUS, 0.0)),
        line("edge", Point3::new(RADIUS, 0.0, 0.0)),
    ]);
    let blend = |name: &str, supports: [&str; 2], spine: &str, radius: f64| {
        let construction = id!(ProceduralSurfaceId, format!("{name}-construction"));
        (
            Surface {
                id: id!(SurfaceId, name),
                geometry: SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
                source_object: None,
            },
            ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Blend(
                    BlendSurfacePayload::try_new(
                        supports.map(|support| {
                            Some(BlendSupport {
                                surface: id!(SurfaceId, support),
                                reversed: false,
                            })
                        }),
                        Some(id!(CurveId, spine)),
                        BlendRadiusLaw::constant(radius).unwrap(),
                        BlendCrossSection::Circular,
                        CacheContract::from_form(None),
                    )
                    .unwrap(),
                ),
                None,
            ),
        )
    };
    for (surface, procedural) in [
        blend("pair", ["floor", "wall"], "edge", 0.0),
        blend("blend", ["first-plane", "pair"], "spine", RADIUS),
    ] {
        ir.geometry.surfaces.push(surface);
        ir.geometry.procedural_surfaces.push(procedural);
    }
    ir
}

#[test]
fn a_ball_on_a_support_pair_touches_its_common_edge() {
    crate::test_support::with_decode_context(|ctx| {
        // From the ball centre, the contact on x = 0 lies along -x and the
        // contact on the edge along -y; (-x) × (-y) = +z, so on a spine along
        // +z the s = 0 rail is on the pair, and the rail on x = 0 is at s = 1.
        let ir = blend_on_a_support_pair();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = super::super::GeometryWorkBudget::from_context(
            ctx,
            super::super::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        let boundary = super::super::blend_support_section_boundary_with_index_and_budget(
            &index,
            &id!(SurfaceId, "blend"),
            0,
            1.0,
            &budget,
        )
        .unwrap();
        assert_eq!(boundary, 1.0);
        assert!(budget.take_blend_section_orders_assumed().is_empty());
    });
}

#[test]
fn a_ball_off_its_support_pair_edge_by_its_spine_fit_has_no_section() {
    crate::test_support::with_decode_context(|ctx| {
        // The spine chart x = 2, y = 2.1 states a fit tolerance of 0.25. The
        // centre is at 2.1 from the common edge, which is exact, so the edge
        // contact has no radius certificate within the linear tolerance.
        let mut ir = blend_on_a_support_pair();
        let spine = id!(CurveId, "spine");
        let carrier = ir
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id == spine)
            .unwrap();
        carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(
                Point3::new(RADIUS, RADIUS + 0.1, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ));
        let side = |name: &str| IntcurveSupportSide {
            surface: Some(id!(SurfaceId, name)),
            pcurve: None,
        };
        ir.geometry
            .add_procedural_curve(
                &spine,
                ProceduralCurve::new(
                    id!(ProceduralCurveId, "spine-construction"),
                    ProceduralCurveDefinition::Intersection {
                        context: IntcurveSupportContext::try_new(
                            [side("first-plane"), side("pair")],
                            [0.0, 10.0],
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .unwrap(),
                        asm: None,
                        cache: Some(LegacyCache::try_new(0.25).unwrap()),
                    },
                ),
            )
            .unwrap();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = super::super::GeometryWorkBudget::from_context(
            ctx,
            super::super::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        let frame = super::super::blend_surface_frame_with_index_and_budget(
            &index,
            &id!(SurfaceId, "blend"),
            1.0,
            0,
            &budget,
        )
        .unwrap();
        assert!(frame.is_none());
    });
}

/// The degree-one pcurve from `(0, s)` to `(1, s)`.
fn rail_pcurve(s: f64) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    let points = [[0.0, s], [1.0, s]]
        .map(|[u, v]| {
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, v)).unwrap()
        })
        .to_vec();
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial { points },
            false,
        )
        .unwrap(),
    }
}

/// [`blend_between_planes`] with a spine along +z, and a lane on the blend
/// of an intersection construction, at the rail `s` of the blend's first
/// support in the serialized order. The face's coedge uses a pcurve that
/// copies the lane.
fn blend_with_a_completed_lane(s: f64) -> CadIr {
    let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
    let rail = id!(CurveId, "first-rail");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: rail.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, RADIUS, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &rail,
            ProceduralCurve::new(
                id!(ProceduralCurveId, "first-rail-construction"),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(id!(SurfaceId, "first-plane")),
                                pcurve: None,
                            },
                            IntcurveSupportSide {
                                surface: Some(id!(SurfaceId, "blend")),
                                pcurve: Some(rail_pcurve(s).into()),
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
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: id!(cadmpeg_ir::ids::PcurveId, "section-pcurve"),
            geometry: rail_pcurve(s),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
    ir.geometry.coedges[0]
        .pcurves
        .push(cadmpeg_ir::topology::PcurveUse {
            pcurve: id!(cadmpeg_ir::ids::PcurveId, "section-pcurve"),
            isoparametric: None,
            parameter_range: None,
        });
    ir
}

fn lane(ir: &CadIr) -> Option<&cadmpeg_ir::geometry::pcurve::PcurveGeometry> {
    ir.geometry
        .procedural_curves
        .iter()
        .find_map(|procedural| match procedural.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => context.sides()[1]
                .pcurve
                .as_ref()
                .map(|pcurve| &pcurve.geometry),
            _ => None,
        })
}

#[test]
fn a_reordered_blend_states_its_lanes_completed_under_an_assumed_order_on_their_rails() {
    crate::test_support::with_decode_context(|ctx| {
        // Completion assumed the serialized order and put the first support's
        // rail at s = 0. The s = 0 rail is on the second support, so the
        // reordered blend has the first support's rail at s = 1.
        let mut ir = blend_with_a_completed_lane(0.0);
        let mut completed = super::super::CompletedRailOrders::default();
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        completed.record(
            &ir,
            (0, &std::collections::BTreeSet::new(), 0),
            &assumed,
            &std::collections::BTreeMap::new(),
        );
        let reordered =
            super::super::state_blend_supports_in_rail_order(ctx, &mut ir, &completed).unwrap();
        assert_eq!(reordered, 1);
        assert_eq!(
            blend(&ir).supports()[0].as_ref().unwrap().surface,
            id!(SurfaceId, "second-plane")
        );
        assert_eq!(lane(&ir), Some(&rail_pcurve(1.0)));
        assert_eq!(ir.geometry.pcurves[0].geometry, rail_pcurve(1.0));
    });
}

#[test]
fn a_blend_whose_completion_read_its_serialized_order_keeps_it_and_its_lanes() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(0.0);
        let before = blend(&ir).clone();
        let mut completed = super::super::CompletedRailOrders::default();
        let read = std::collections::BTreeMap::from([(
            id!(SurfaceId, "blend").to_string(),
            std::collections::BTreeSet::from([0]),
        )]);
        completed.record(
            &ir,
            (0, &std::collections::BTreeSet::new(), 0),
            &std::collections::BTreeSet::new(),
            &read,
        );
        let reordered =
            super::super::state_blend_supports_in_rail_order(ctx, &mut ir, &completed).unwrap();
        assert_eq!(reordered, 0);
        assert_eq!(blend(&ir), &before);
        assert_eq!(lane(&ir), Some(&rail_pcurve(0.0)));
        assert_eq!(ir.geometry.pcurves[0].geometry, rail_pcurve(0.0));
    });
}

#[test]
fn a_reordered_blend_keeps_the_lanes_that_completion_did_not_derive() {
    crate::test_support::with_decode_context(|ctx| {
        // A lane stated before completion is in the order the reorder reads.
        let mut ir = blend_with_a_completed_lane(1.0);
        let mut completed = super::super::CompletedRailOrders::default();
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        let stated = super::super::CompletedRailOrders::stated_lanes(&ir, 0);
        completed.record(
            &ir,
            (0, &stated, 0),
            &assumed,
            &std::collections::BTreeMap::new(),
        );
        let reordered =
            super::super::state_blend_supports_in_rail_order(ctx, &mut ir, &completed).unwrap();
        assert_eq!(reordered, 1);
        assert_eq!(lane(&ir), Some(&rail_pcurve(1.0)));
        assert_eq!(ir.geometry.pcurves[0].geometry, rail_pcurve(1.0));
    });
}

#[test]
fn a_state_that_reads_its_rail_orders_on_workers_reorders_the_blends_an_ordered_read_does() {
    crate::test_support::with_decode_context(|ctx| {
        let solves = crate::xt::emitted::replay_solves::ReplaySolves::default();
        for (direction, expected) in [
            (Vector3::new(0.0, 0.0, 1.0), 1),
            (Vector3::new(0.0, 0.0, -1.0), 0),
        ] {
            let mut ir = blend_between_planes(direction);
            let reordered = super::super::state_blend_supports_in_rail_order_with_solves(
                ctx,
                &mut ir,
                &super::super::CompletedRailOrders::default(),
                Some(&solves),
            )
            .unwrap();
            assert_eq!(reordered, expected);
        }
    });
}

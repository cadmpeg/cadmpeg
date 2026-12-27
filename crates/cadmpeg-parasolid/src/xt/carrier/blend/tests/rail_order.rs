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

const RADIUS: f64 = 2.0;

macro_rules! id {
    ($kind:ty, $name:expr) => {
        <$kind>::mint(format!("test:model:entity#synthetic:{}", $name)).expect("identity grammar")
    };
}

fn blend_between_planes(spine_direction: Vector3) -> CadIr {
    let mut ir = CadIr::empty();
    let plane = |name: &str, normal: Vector3| {
        Surface::new(
            id!(SurfaceId, name),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        )
    };
    ir.geometry.surfaces.extend([
        plane("first-plane", Vector3::new(1.0, 0.0, 0.0)),
        plane("second-plane", Vector3::new(0.0, 1.0, 0.0)),
    ]);
    ir.geometry.curves.push(Curve::new(
        id!(CurveId, "spine"),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(RADIUS, RADIUS, 0.0), spine_direction).unwrap(),
        )),
    ));
    let construction = id!(ProceduralSurfaceId, "blend-construction");
    ir.geometry.surfaces.push(Surface::new(
        id!(SurfaceId, "blend"),
        SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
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
        ir.geometry
            .vertices
            .push(Vertex::new(id!(VertexId, name), id!(PointId, name)));
    }
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(
            id!(VertexId, "first-contact"),
            id!(VertexId, "second-contact"),
        )),
        ..Edge::new(id!(EdgeId, "section"), EdgeCarrier::unbounded(None))
    });
    ir.geometry.coedges.push(Coedge::new(
        id!(CoedgeId, "section-use"),
        id!(LoopId, "loop"),
        id!(EdgeId, "section"),
        id!(CoedgeId, "section-use"),
        Sense::Forward,
    ));
    ir.geometry.loops.push(Loop {
        id: id!(LoopId, "loop"),
        face: id!(FaceId, "face"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![id!(CoedgeId, "section-use")], Vec::new()).unwrap(),
        ),
    });
    ir.geometry.faces.push(Face::new(
        id!(FaceId, "face"),
        id!(ShellId, "shell"),
        id!(SurfaceId, "blend"),
        Sense::Forward,
        FaceLoops::unspecified(vec![id!(LoopId, "loop")]),
    ));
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

fn blend_on_a_support_pair() -> CadIr {
    let mut ir = CadIr::empty();
    let plane = |name: &str, origin: Point3, normal: Vector3| {
        Surface::new(
            id!(SurfaceId, name),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(origin, normal, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            )),
        )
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
    let line = |name: &str, origin: Point3| {
        Curve::new(
            id!(CurveId, name),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(origin, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            )),
        )
    };
    ir.geometry.curves.extend([
        line("spine", Point3::new(RADIUS, RADIUS, 0.0)),
        line("edge", Point3::new(RADIUS, 0.0, 0.0)),
    ]);
    let blend = |name: &str, supports: [&str; 2], spine: &str, radius: f64| {
        let construction = id!(ProceduralSurfaceId, format!("{name}-construction"));
        (
            Surface::new(
                id!(SurfaceId, name),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ),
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
            ..IntcurveSupportSide::new()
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

/// The blend between two planes whose spine construction, with a cache
/// tolerance of 0.25, states a row on the offset of the second plane. The row
/// places the contact at `x` where the spine parameter is 1, and under the
/// ball centre where it is 0.
fn blend_with_a_spine_row(x: f64) -> CadIr {
    let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
    ir.geometry.surfaces.push(Surface::new(
        id!(SurfaceId, "second-offset"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, RADIUS, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry
        .add_procedural_curve(
            &id!(CurveId, "spine"),
            ProceduralCurve::new(
                id!(ProceduralCurveId, "spine-construction"),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide::new(),
                            IntcurveSupportSide {
                                surface: Some(id!(SurfaceId, "second-offset")),
                                pcurve: Some(row_pcurve([RADIUS, x]).into()),
                                ..IntcurveSupportSide::new()
                            },
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                    asm: None,
                    cache: Some(LegacyCache::try_new(0.25).unwrap()),
                },
            ),
        )
        .unwrap();
    ir
}

/// The contact of the blend with its second plane at the spine parameter 1.
fn second_contact(ir: &CadIr) -> Point3 {
    crate::test_support::with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let budget = super::super::GeometryWorkBudget::from_context(
            ctx,
            super::super::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        super::super::blend_surface_point_inner_with_index_and_budget(
            &index,
            &id!(SurfaceId, "blend"),
            1.0,
            0.0,
            0,
            &budget,
        )
        .unwrap()
        .expect("a rail point")
    })
}

#[test]
fn a_spine_row_that_misses_the_ball_is_no_contact() {
    let contact = second_contact(&blend_with_a_spine_row(4.0));
    assert!(contact.distance(Point3::new(RADIUS, 0.0, 1.0)) < 1.0e-9);
}

#[test]
fn a_spine_row_on_the_ball_within_the_spine_tolerance_is_the_contact() {
    let contact = second_contact(&blend_with_a_spine_row(2.5));
    assert!(contact.distance(Point3::new(2.5, 0.0, 1.0)) < 1.0e-9);
}

/// A blend whose supports meet the ball ten degrees apart, in rail order, on a
/// spine that runs through the ball centres at its nodes 0, 1 and 2 and bends
/// towards the supports between them. The row of the spine on the offset of
/// the second support names a point beyond the contact with the first. The
/// face reaches from 0 to 1.5 along the spine.
fn blend_on_a_coarse_spine() -> CadIr {
    use cadmpeg_ir::geometry::nurbs::{
        NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
    };

    const HALF_WIDTH: f64 = 5.0;
    let (sine, cosine) = 10.0_f64.to_radians().sin_cos();
    let mut ir = blend_with_a_spine_row(0.0);
    let geometry = &mut ir.geometry;
    geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap(),
    ));
    let across = |distance: f64, along: f64, z: f64| {
        Point3::new(
            -distance * sine + along * cosine,
            RADIUS - distance * cosine - along * sine,
            z,
        )
    };
    geometry.surfaces[1].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(
                1,
                vec![-HALF_WIDTH, -HALF_WIDTH, HALF_WIDTH, HALF_WIDTH],
                false,
            ),
            NurbsSurfaceAxis::new(1, vec![-1.0, -1.0, 3.0, 3.0], false),
            NurbsSurfaceLanes::new(
                [-HALF_WIDTH, HALF_WIDTH]
                    .map(|along| [-1.0, 3.0].map(|z| across(RADIUS, along, z)).to_vec())
                    .to_vec(),
                None,
            ),
            false,
        )
        .unwrap(),
    ));
    let offset = id!(ProceduralSurfaceId, "offset-construction");
    let offset_surface = geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == id!(SurfaceId, "second-offset"))
        .unwrap();
    offset_surface.geometry = SurfaceGeometry::Procedural {
        construction: offset.clone(),
        cache: None,
    };
    geometry.procedural_surfaces.push(ProceduralSurface::new(
        offset,
        ProceduralSurfaceDefinition::Offset(
            cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                id!(SurfaceId, "second-plane"),
                cadmpeg_ir::scalar::FiniteReal::new(RADIUS).unwrap(),
            ),
        ),
        None,
    ));
    geometry.curves[0].geometry = CurveGeometry::Procedural {
        construction: id!(ProceduralCurveId, "spine-construction"),
        cache: Some(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
                [
                    [RADIUS, 0.0],
                    [RADIUS - 0.4, 0.5],
                    [RADIUS, 1.0],
                    [RADIUS - 0.4, 1.5],
                    [RADIUS, 2.0],
                ]
                .map(|[y, z]| Point3::new(0.0, y, z))
                .to_vec(),
                None,
                false,
            )
            .unwrap(),
        )),
    };
    geometry.procedural_curves[0].edit_definition(|definition| {
        let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
            panic!("the fixture's spine is an intersection");
        };
        context.set_unmapped_pcurve(1, Some(beyond_the_first_contact()));
    });
    for (point, [y, z]) in geometry
        .points
        .iter_mut()
        .zip([[RADIUS, 0.0], [RADIUS - 0.2, 1.5]])
    {
        *point = Point::new(
            point.id.clone(),
            FinitePoint3::new(Point3::new(0.0, y, z)).unwrap(),
            None,
        );
    }
    ir
}

/// The row at 0.7 across the second support, from 0 to 2 along the spine.
fn beyond_the_first_contact() -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    let points = [0.0, 2.0]
        .map(|z| {
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.7, z)).unwrap()
        })
        .to_vec();
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 2.0, 2.0],
            PcurveNurbsPoles::Polynomial { points },
            false,
        )
        .unwrap(),
    }
}

#[test]
fn a_coarse_spine_states_the_rail_order_at_its_nodes_where_its_sections_disagree() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_on_a_coarse_spine();
        let first = blend(&ir).supports()[0].clone();
        super::super::state_blend_supports_in_rail_order(
            ctx,
            &mut ir,
            &super::super::CompletedRailOrders::default(),
        )
        .unwrap();
        assert_eq!(blend(&ir).supports()[0], first);
    });
}

#[test]
fn a_section_whose_row_disagrees_with_the_solved_contact_takes_the_rail_order_of_its_blend() {
    crate::test_support::with_decode_context(|ctx| {
        let ir = blend_on_a_coarse_spine();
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
        assert_eq!(boundary, 0.0);
    });
}

fn rail_pcurve(s: f64) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    row_pcurve([s, s])
}

/// The line over the parameters 0 to 1 whose second coordinate goes from
/// `first` to `last`.
fn row_pcurve([first, last]: [f64; 2]) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    let points = [[0.0, first], [1.0, last]]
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

fn blend_with_a_completed_lane(s: f64) -> CadIr {
    let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
    let rail = id!(CurveId, "first-rail");
    ir.geometry.curves.push(Curve::new(
        rail.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, RADIUS, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
    ));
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
                                ..IntcurveSupportSide::new()
                            },
                            IntcurveSupportSide {
                                surface: Some(id!(SurfaceId, "blend")),
                                pcurve: Some(rail_pcurve(s).into()),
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
        .push(cadmpeg_ir::topology::PcurveUse::new(id!(
            cadmpeg_ir::ids::PcurveId,
            "section-pcurve"
        )));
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

#[track_caller]
fn reorder_completed(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    stated: &std::collections::BTreeSet<(usize, usize)>,
    assumed: &std::collections::BTreeSet<String>,
    read: &std::collections::BTreeMap<String, std::collections::BTreeSet<usize>>,
) -> usize {
    let mut completed = super::super::CompletedRailOrders::default();
    completed.record(ir, (0, stated, 0), assumed, read);
    super::super::state_blend_supports_in_rail_order(ctx, ir, &completed).unwrap()
}

#[track_caller]
fn assert_lanes_on_rail(ir: &CadIr, s: f64) {
    assert_eq!(lane(ir), Some(&rail_pcurve(s)));
    assert_eq!(ir.geometry.pcurves[0].geometry, rail_pcurve(s));
}

#[test]
fn a_reordered_blend_states_its_lanes_completed_under_an_assumed_order_on_their_rails() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(0.0);
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        let reordered = reorder_completed(
            ctx,
            &mut ir,
            &std::collections::BTreeSet::new(),
            &assumed,
            &std::collections::BTreeMap::new(),
        );
        assert_eq!(reordered, 1);
        assert_eq!(
            blend(&ir).supports()[0].as_ref().unwrap().surface,
            id!(SurfaceId, "second-plane")
        );
        assert_lanes_on_rail(&ir, 1.0);
    });
}

fn first_support_after_the_early_reorder(mut ir: CadIr, surface_start: usize) -> SurfaceId {
    crate::test_support::with_decode_context(|ctx| {
        super::super::state_solved_blend_supports_in_rail_order(ctx, &mut ir, surface_start)
            .unwrap();
    });
    blend(&ir).supports()[0].as_ref().unwrap().surface.clone()
}

#[test]
fn only_a_new_blend_on_solved_supports_takes_its_rail_order_before_completion() {
    let on_planes = || blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(
        first_support_after_the_early_reorder(on_planes(), 0),
        id!(SurfaceId, "second-plane")
    );
    let end = on_planes().geometry.surfaces.len();
    assert_eq!(
        first_support_after_the_early_reorder(on_planes(), end),
        id!(SurfaceId, "first-plane")
    );
}

/// The blend between two planes, and the blend of the ball that is larger by
/// one between the planes that lie one farther from the same spine. No face
/// lies on the second blend.
fn blend_with_its_offset() -> CadIr {
    let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, 1.0));
    for (name, normal) in [
        ("first-farther", Vector3::new(1.0, 0.0, 0.0)),
        ("second-farther", Vector3::new(0.0, 1.0, 0.0)),
    ] {
        ir.geometry.surfaces.push(Surface::new(
            id!(SurfaceId, name),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(-normal.x, -normal.y, 0.0),
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        ));
    }
    let construction = id!(ProceduralSurfaceId, "offset-construction");
    ir.geometry.surfaces.push(Surface::new(
        id!(SurfaceId, "offset-blend"),
        SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    let support = |name: &str, reversed| {
        Some(BlendSupport {
            surface: id!(SurfaceId, name),
            reversed,
        })
    };
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(
            BlendSurfacePayload::try_new(
                [
                    support("first-farther", true),
                    support("second-farther", false),
                ],
                Some(id!(CurveId, "spine")),
                BlendRadiusLaw::constant(-RADIUS - 1.0).unwrap(),
                BlendCrossSection::Circular,
                CacheContract::from_form(None),
            )
            .unwrap(),
        ),
        None,
    ));
    ir
}

#[test]
fn the_offset_of_a_reordered_blend_takes_the_same_rail_order() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_its_offset();
        super::super::state_solved_blend_supports_in_rail_order(ctx, &mut ir, 0).unwrap();
        let first_supports: Vec<_> = ir
            .geometry
            .procedural_surfaces
            .iter()
            .map(|procedural| match procedural.definition() {
                ProceduralSurfaceDefinition::Blend(payload) => {
                    payload.supports()[0].as_ref().unwrap().surface.clone()
                }
                _ => panic!("the fixture's constructions are blends"),
            })
            .collect();
        assert_eq!(
            first_supports,
            [
                id!(SurfaceId, "second-plane"),
                id!(SurfaceId, "second-farther")
            ]
        );
    });
}

/// The lane at the section parameter `s` after the derived lanes that raise
/// the tolerance of their curve took the rail that is nearer to it, and the
/// supports of the blend their rail order.
fn lane_moved_from(
    s: f64,
    mut stated: std::collections::BTreeSet<(usize, usize)>,
) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(s);
        let ledger = crate::xt::carrier::support_uv::CompletionLedger::default();
        ledger.require(
            &ir.geometry.procedural_curves[0].id,
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(4.0 * RADIUS).unwrap(),
        );
        let budget = super::super::GeometryWorkBudget::from_context(
            ctx,
            super::super::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        crate::xt::carrier::pcurves::move_lanes_to_their_rail(
            &mut ir,
            (0, &mut stated),
            &ledger,
            &budget,
        )
        .unwrap();
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        let read = std::collections::BTreeMap::new();
        assert_eq!(reorder_completed(ctx, &mut ir, &stated, &assumed, &read), 1);
        lane(&ir).expect("a lane").clone()
    })
}

#[test]
fn a_derived_lane_on_the_wrong_rail_moves_to_the_rail_of_its_curve() {
    let derived = std::collections::BTreeSet::new();
    assert_eq!(lane_moved_from(0.0, derived), rail_pcurve(1.0));
}

#[test]
fn a_lane_that_the_source_states_stays_on_its_rail() {
    let stated = std::collections::BTreeSet::from([(0, 1)]);
    assert_eq!(lane_moved_from(0.0, stated), rail_pcurve(0.0));
}

#[test]
fn a_blend_whose_completion_read_its_serialized_order_keeps_it_and_its_lanes() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(0.0);
        let before = blend(&ir).clone();
        let read = std::collections::BTreeMap::from([(
            id!(SurfaceId, "blend").to_string(),
            std::collections::BTreeSet::from([0]),
        )]);
        let reordered = reorder_completed(
            ctx,
            &mut ir,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            &read,
        );
        assert_eq!(reordered, 0);
        assert_eq!(blend(&ir), &before);
        assert_lanes_on_rail(&ir, 0.0);
    });
}

#[test]
fn a_reordered_blend_keeps_the_lanes_that_completion_did_not_derive() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(1.0);
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        let stated = super::super::CompletedRailOrders::stated_lanes(&ir, 0);
        let reordered = reorder_completed(
            ctx,
            &mut ir,
            &stated,
            &assumed,
            &std::collections::BTreeMap::new(),
        );
        assert_eq!(reordered, 1);
        assert_lanes_on_rail(&ir, 1.0);
    });
}

#[test]
fn replayed_state_with_interleaved_rail_hits_and_misses_matches_serial_order() {
    use crate::xt::emitted::replay_solves::{ReplaySolves, StateBaseline};
    use std::sync::Arc;

    let tagged_blend = |tag: &str, direction: Vector3| -> CadIr {
        let mut ir = blend_between_planes(direction);
        let rename = |s: &str| format!("test:model:entity#synthetic:{tag}-{s}");
        for surface in &mut ir.geometry.surfaces {
            let tail = surface.id.as_str().split("synthetic:").nth(1).unwrap();
            surface.id = SurfaceId::mint(rename(tail)).unwrap();
            if let SurfaceGeometry::Procedural { construction, .. } = &mut surface.geometry {
                let ctail = construction.as_str().split("synthetic:").nth(1).unwrap();
                *construction = ProceduralSurfaceId::mint(rename(ctail)).unwrap();
            }
        }
        for proc_surf in &mut ir.geometry.procedural_surfaces {
            let tail = proc_surf.id.as_str().split("synthetic:").nth(1).unwrap();
            proc_surf.id = ProceduralSurfaceId::mint(rename(tail)).unwrap();
            proc_surf.edit_definition(|def| {
                if let ProceduralSurfaceDefinition::Blend(payload) = def {
                    let mut supports = payload.supports().clone();
                    for support in supports.iter_mut().flatten() {
                        let stail = support.surface.as_str().split("synthetic:").nth(1).unwrap();
                        support.surface = SurfaceId::mint(rename(stail)).unwrap();
                    }
                    payload.set_supports(supports);
                    if let Some(spine) = payload.spine().as_ref() {
                        let sp_tail = spine.as_str().split("synthetic:").nth(1).unwrap();
                        payload.set_spine(Some(CurveId::mint(rename(sp_tail)).unwrap()));
                    }
                }
            });
        }
        for curve in &mut ir.geometry.curves {
            let tail = curve.id.as_str().split("synthetic:").nth(1).unwrap();
            curve.id = CurveId::mint(rename(tail)).unwrap();
        }
        for pt in &mut ir.geometry.points {
            let tail = pt.id.as_str().split("synthetic:").nth(1).unwrap();
            pt.id = PointId::mint(rename(tail)).unwrap();
        }
        for v in &mut ir.geometry.vertices {
            let tail = v.id.as_str().split("synthetic:").nth(1).unwrap();
            v.id = VertexId::mint(rename(tail)).unwrap();
            let ptail = v.point.as_str().split("synthetic:").nth(1).unwrap();
            v.point = PointId::mint(rename(ptail)).unwrap();
        }
        for e in &mut ir.geometry.edges {
            let tail = e.id.as_str().split("synthetic:").nth(1).unwrap();
            e.id = EdgeId::mint(rename(tail)).unwrap();
            if let Some(ends) = e.ends.as_mut() {
                let st = ends.start.as_str().split("synthetic:").nth(1).unwrap();
                let en = ends.end.as_str().split("synthetic:").nth(1).unwrap();
                ends.start = VertexId::mint(rename(st)).unwrap();
                ends.end = VertexId::mint(rename(en)).unwrap();
            }
        }
        for c in &mut ir.geometry.coedges {
            let tail = c.id.as_str().split("synthetic:").nth(1).unwrap();
            c.id = CoedgeId::mint(rename(tail)).unwrap();
            let ltail = c.owner_loop.as_str().split("synthetic:").nth(1).unwrap();
            c.owner_loop = LoopId::mint(rename(ltail)).unwrap();
            let etail = c.edge.as_str().split("synthetic:").nth(1).unwrap();
            c.edge = EdgeId::mint(rename(etail)).unwrap();
            let rtail = c.radial_next.as_str().split("synthetic:").nth(1).unwrap();
            c.radial_next = CoedgeId::mint(rename(rtail)).unwrap();
        }
        for lp in &mut ir.geometry.loops {
            let tail = lp.id.as_str().split("synthetic:").nth(1).unwrap();
            lp.id = LoopId::mint(rename(tail)).unwrap();
            let ftail = lp.face.as_str().split("synthetic:").nth(1).unwrap();
            lp.face = FaceId::mint(rename(ftail)).unwrap();
            if let LoopBoundary::Ring(ring) = &mut lp.boundary {
                let coedges = ring
                    .coedges()
                    .iter()
                    .map(|cid| {
                        let ctail = cid.as_str().split("synthetic:").nth(1).unwrap();
                        CoedgeId::mint(rename(ctail)).unwrap()
                    })
                    .collect();
                lp.boundary = LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).unwrap());
            }
        }
        for face in &mut ir.geometry.faces {
            let tail = face.id.as_str().split("synthetic:").nth(1).unwrap();
            face.id = FaceId::mint(rename(tail)).unwrap();
            let stail = face.shell.as_str().split("synthetic:").nth(1).unwrap();
            face.shell = ShellId::mint(rename(stail)).unwrap();
            let sutail = face.surface.as_str().split("synthetic:").nth(1).unwrap();
            face.surface = SurfaceId::mint(rename(sutail)).unwrap();
            let loops = face
                .loops
                .stated()
                .map(|lid| {
                    let ltail = lid.as_str().split("synthetic:").nth(1).unwrap();
                    LoopId::mint(rename(ltail)).unwrap()
                })
                .collect();
            face.loops = FaceLoops::unspecified(loops);
        }
        ir
    };

    let merge = |parts: Vec<CadIr>| -> CadIr {
        let mut out = CadIr::empty();
        for p in parts {
            out.geometry.surfaces.extend(p.geometry.surfaces);
            out.geometry
                .procedural_surfaces
                .extend(p.geometry.procedural_surfaces);
            out.geometry.curves.extend(p.geometry.curves);
            out.geometry.points.extend(p.geometry.points);
            out.geometry.vertices.extend(p.geometry.vertices);
            out.geometry.edges.extend(p.geometry.edges);
            out.geometry.coedges.extend(p.geometry.coedges);
            out.geometry.loops.extend(p.geometry.loops);
            out.geometry.faces.extend(p.geometry.faces);
        }
        out
    };

    let b0 = tagged_blend("b0", Vector3::new(0.0, 0.0, 1.0));
    let b1 = tagged_blend("b1", Vector3::new(0.0, 0.0, -1.0));
    let b2 = tagged_blend("b2", Vector3::new(0.0, 0.0, 1.0));

    let baseline = Arc::new(StateBaseline::for_test(&[(10, 0), (20, 1)]));
    let solves = ReplaySolves::default();

    crate::test_support::with_decode_context(|ctx| {
        let mut warm = b1.clone();
        let warm_solves = solves.at_mark(&baseline, 10);
        assert_eq!(
            super::super::state_blend_supports_in_rail_order_with_solves(
                ctx,
                &mut warm,
                &super::super::CompletedRailOrders::default(),
                Some(&warm_solves),
            )
            .unwrap(),
            0
        );

        let mut parallel_ir = merge(vec![b0.clone(), b1.clone(), b2.clone()]);
        let replay_solves = solves.at_mark(&baseline, 20);
        let reordered = super::super::state_blend_supports_in_rail_order_with_solves(
            ctx,
            &mut parallel_ir,
            &super::super::CompletedRailOrders::default(),
            Some(&replay_solves),
        )
        .unwrap();

        let mut serial_ir = merge(vec![b0, b1, b2]);
        let serial_reordered = super::super::state_blend_supports_in_rail_order_with_solves(
            ctx,
            &mut serial_ir,
            &super::super::CompletedRailOrders::default(),
            None,
        )
        .unwrap();

        assert_eq!(reordered, 2);
        assert_eq!(reordered, serial_reordered);
        assert_eq!(
            parallel_ir.geometry.procedural_surfaces,
            serial_ir.geometry.procedural_surfaces
        );
    });
}

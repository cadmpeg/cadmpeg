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
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};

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
        assert_eq!(reordered.reordered, 1);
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
        assert_eq!(again.reordered, 0);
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
        assert_eq!(reordered.reordered, 0);
        assert_eq!(blend(&ir), &before);
    });
}

/// The first support of a blend between the planes after the reorder. Its spine
/// runs along `z` and turns back in the last chord, so that its sections
/// disagree. With `rails`, the model has the curves in which it meets the planes.
fn first_support_beside_a_coarse_spine(z: f64, rails: bool, tolerance: f64) -> SurfaceId {
    let mut ir = blend_between_planes(Vector3::new(0.0, 0.0, z));
    ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(tolerance).unwrap();
    let end = Point3::new(5.0, 5.0, 9.8 * z);
    let spine = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 10.0, 14.0, 14.0],
        vec![
            Point3::new(RADIUS, RADIUS, 0.0),
            Point3::new(RADIUS, RADIUS, 10.0 * z),
            end,
        ],
        None,
        false,
    )
    .unwrap();
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spine));
    let contacts = [Point3::new(0.0, RADIUS, 0.0), Point3::new(RADIUS, 0.0, 0.0)];
    let vertices = [Point3::new(0.0, RADIUS, z), end];
    for (name, position) in ["first-contact", "second-contact"]
        .into_iter()
        .zip(vertices)
    {
        let id = id!(PointId, name);
        let mut points = ir.geometry.points.iter_mut();
        let point = points.find(|point| point.id == id).unwrap();
        *point = Point::new(id, FinitePoint3::new(position).unwrap(), None);
    }
    let planes = ["first-plane", "second-plane"].into_iter().zip(contacts);
    for (plane, contact) in planes.filter(|_| rails) {
        let rail = id!(CurveId, format!("{plane}-rail"));
        let line = LineCurve::try_new(contact, Vector3::new(0.0, 0.0, z)).unwrap();
        ir.geometry.curves.push(Curve::new(
            rail.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let sides = [plane, "blend"].map(|surface| IntcurveSupportSide {
            surface: Some(id!(SurfaceId, surface)),
            ..IntcurveSupportSide::new()
        });
        let context = IntcurveSupportContext::try_new(
            sides,
            [0.0, 8.0],
            [Vec::new(), Vec::new(), Vec::new()],
        );
        let construction = ProceduralCurve::new(
            id!(ProceduralCurveId, format!("{plane}-rail-construction")),
            ProceduralCurveDefinition::Intersection {
                context: context.unwrap(),
                asm: None,
                cache: None,
            },
        );
        ir.geometry
            .add_procedural_curve(&rail, construction)
            .unwrap();
    }
    crate::test_support::with_decode_context(|ctx| {
        let completed = super::super::CompletedRailOrders::default();
        super::super::state_blend_supports_in_rail_order(ctx, &mut ir, &completed).unwrap();
    });
    blend(&ir).supports()[0].as_ref().unwrap().surface.clone()
}

#[test]
fn the_curves_on_the_supports_decide_the_rail_order_where_the_sections_disagree() {
    let [first, second] = ["first-plane", "second-plane"].map(|name| id!(SurfaceId, name));
    let after = first_support_beside_a_coarse_spine;
    assert_eq!(after(1.0, true, 1.0e-6), second);
    assert_eq!(after(-1.0, true, 1.0e-6), first);
    // Without the curves, or where the rails are nearer than the tolerance, the
    // serialized order stays.
    assert_eq!(after(1.0, false, 1.0e-6), first);
    assert_eq!(after(1.0, true, 5.0), first);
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

fn rail_pcurve(s: f64) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    row_pcurve([s, s])
}

/// The line over the parameters 0 to 1 whose second coordinate goes from
/// `first` to `last`.
fn row_pcurve([first, last]: [f64; 2]) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    let points = [[0.0, first], [1.0, last]]
        .map(|[u, v]| {
            cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, v)).unwrap()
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
    blend_with_a_lane_beside(Some(id!(SurfaceId, "first-plane")), s)
}

/// The blend with a completed lane at the section parameter `s`, whose curve
/// has `opposite` on its other side.
fn blend_with_a_lane_beside(opposite: Option<SurfaceId>, s: f64) -> CadIr {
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
                                surface: opposite,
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
    super::super::state_blend_supports_in_rail_order(ctx, ir, &completed)
        .unwrap()
        .reordered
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

fn reorder_solved(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    surface_start: usize,
) {
    let budget = super::super::GeometryWorkBudget::from_context(
        ctx,
        super::super::MAX_ADAPTIVE_GEOMETRY_WORK,
    );
    super::super::state_solved_blend_supports_in_rail_order(ctx, ir, surface_start, &budget)
        .unwrap();
}

fn first_support_after_the_early_reorder(mut ir: CadIr, surface_start: usize) -> SurfaceId {
    crate::test_support::with_decode_context(|ctx| {
        reorder_solved(ctx, &mut ir, surface_start);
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

/// The first support of the blend and of its offset after the early reorder.
fn first_supports_after_the_early_reorder(mut ir: CadIr) -> Vec<SurfaceId> {
    crate::test_support::with_decode_context(|ctx| reorder_solved(ctx, &mut ir, 0));
    ir.geometry
        .procedural_surfaces
        .iter()
        .map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Blend(payload) => {
                payload.supports()[0].as_ref().unwrap().surface.clone()
            }
            _ => panic!("the fixture's constructions are blends"),
        })
        .collect()
}

#[test]
fn the_offset_of_a_reordered_blend_takes_the_same_rail_order() {
    assert_eq!(
        first_supports_after_the_early_reorder(blend_with_its_offset()),
        [
            id!(SurfaceId, "second-plane"),
            id!(SurfaceId, "second-farther")
        ]
    );
}

#[test]
fn an_offset_with_a_solved_cache_keeps_its_order() {
    let mut ir = blend_with_its_offset();
    let plane = ir
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| surface.geometry.solved().cloned())
        .expect("a solved support");
    let offset = ir.geometry.surfaces.last_mut().unwrap();
    let SurfaceGeometry::Procedural { cache, .. } = &mut offset.geometry else {
        panic!("the last surface of the fixture is the offset blend");
    };
    *cache = Some(plane);
    assert_eq!(
        first_supports_after_the_early_reorder(ir),
        [
            id!(SurfaceId, "second-plane"),
            id!(SurfaceId, "first-farther")
        ]
    );
}

#[test]
fn an_offset_with_a_native_form_keeps_its_order() {
    let mut ir = blend_with_its_offset();
    let offset = ir.geometry.procedural_surfaces.last_mut().unwrap();
    offset.edit_definition(|definition| {
        let ProceduralSurfaceDefinition::Blend(payload) = definition else {
            panic!("the last construction of the fixture is the offset blend");
        };
        *payload = BlendSurfacePayload::try_new(
            payload.supports().clone(),
            payload.spine().clone(),
            BlendRadiusLaw::constant(-RADIUS - 1.0).unwrap(),
            BlendCrossSection::Circular,
            CacheContract::from_form(Some(Box::new(native_rolling_ball()))),
        )
        .unwrap();
    });
    assert_eq!(
        first_supports_after_the_early_reorder(ir),
        [
            id!(SurfaceId, "second-plane"),
            id!(SurfaceId, "first-farther")
        ]
    );
}

fn native_rolling_ball() -> cadmpeg_ir::geometry::blends::RollingBallConstruction {
    use cadmpeg_ir::geometry::blends::{
        RollingBallConstruction, RollingBallRadiusSelector, RollingBallSide,
    };
    use cadmpeg_ir::geometry::variable_blends::VariableBlendSupportKind;
    let side = || {
        RollingBallSide::new(
            VariableBlendSupportKind::Surface,
            Point3::new(0.0, 0.0, 0.0),
        )
    };
    RollingBallConstruction {
        revision: cadmpeg_ir::scalar::PositiveI64::new(1).unwrap(),
        sides: [side(), side()],
        slice: id!(CurveId, "spine"),
        slice_range: [None, None],
        offsets: [-RADIUS - 1.0; 2],
        radius_selector: RollingBallRadiusSelector::None {},
        u_range: [None, None],
        v_range: [None, None],
        shape_prefix: 0,
        parameters: [0.0, 0.0],
        tail: 0,
        cache: cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(
            cadmpeg_ir::geometry::revision_forms::RevisionSurfaceParameterization::default(),
        ),
        discontinuities: std::array::from_fn(|_| Vec::new()),
        tail_flag: false,
        third: None,
        tail_extensions: [0; 3],
    }
}

/// Reorders the blend of [`blend_with_a_completed_lane`]`(s)`. Its curve lies
/// on the first plane, which the rail order states second.
fn reorder_with_a_lane_on_the_first_plane(
    s: f64,
    stated: &std::collections::BTreeSet<(usize, usize)>,
) -> CadIr {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(s);
        let reordered = reorder_completed(
            ctx,
            &mut ir,
            stated,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeMap::new(),
        );
        assert_eq!(reordered, 1);
        ir
    })
}

#[test]
fn a_derived_lane_goes_to_the_rail_of_the_support_that_its_curve_lies_on() {
    let derived = std::collections::BTreeSet::new();
    for s in [0.0, 0.05, 0.95, 1.0] {
        let ir = reorder_with_a_lane_on_the_first_plane(s, &derived);
        assert_lanes_on_rail(&ir, s.max(1.0 - s));
    }
}

#[test]
fn a_lane_that_the_source_states_stays_on_its_rail() {
    let stated = std::collections::BTreeSet::from([(0, 1)]);
    let ir = reorder_with_a_lane_on_the_first_plane(0.0, &stated);
    assert_lanes_on_rail(&ir, 0.0);
}

/// The lane on the blend of [`blend_with_a_completed_lane`]`(s)`, with its
/// supports in rail order, after the repair of lanes that miss the vertices of
/// their edge. The curve lies on the second rail.
fn repaired_lane(s: f64) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    use crate::xt::carrier::{geometry_work, pcurves, support_uv::CompletionLedger};
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(s);
        let orders = super::super::state_blend_supports_in_rail_order(
            ctx,
            &mut ir,
            &super::super::CompletedRailOrders::default(),
        )
        .unwrap();
        assert_eq!(orders.reordered, 1);
        ir.geometry.procedural_curves[0].edit_definition(|definition| {
            let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                panic!("the fixture's curve is an intersection");
            };
            context.set_unmapped_pcurve(0, Some(rail_pcurve(-RADIUS)));
        });
        ir.geometry.surfaces.push(Surface::new(
            id!(SurfaceId, "first-offset"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(RADIUS, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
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
                                IntcurveSupportSide {
                                    surface: Some(id!(SurfaceId, "first-offset")),
                                    pcurve: Some(rail_pcurve(-RADIUS).into()),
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
        ir.geometry.points.push(Point::new(
            id!(PointId, "rail-start"),
            FinitePoint3::new(Point3::new(0.0, RADIUS, 0.0)).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(
            id!(VertexId, "rail-start"),
            id!(PointId, "rail-start"),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                id!(VertexId, "rail-start"),
                id!(VertexId, "first-contact"),
            )),
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(1.0e-3),
            ..Edge::new(
                id!(EdgeId, "rail"),
                EdgeCarrier::new(Some(id!(CurveId, "first-rail")), Some([0.0, 1.0])).unwrap(),
            )
        });
        let ledger = CompletionLedger::default();
        ledger.note_chart_completed(&id!(ProceduralCurveId, "first-rail-construction"), 1);
        let budget = geometry_work::GeometryWorkBudget::from_context(ctx, 1 << 24);
        let transfers = pcurves::TransferBudget::new(1 << 20);
        pcurves::complete_intersection_pcurves_from_opposite_charts_with_budget(
            &mut ir,
            (0, &ledger),
            &transfers,
            &budget,
        )
        .unwrap();
        lane(&ir).expect("a lane on the blend").clone()
    })
}

#[test]
fn a_lane_on_the_other_rail_of_its_blend_is_not_repaired() {
    assert_eq!(repaired_lane(0.0), rail_pcurve(0.0));
    assert_eq!(repaired_lane(0.5), rail_pcurve(1.0));
}

/// The cache tolerance of the curve of [`blend_with_a_completed_lane`]`(s)`
/// after completion and after the reorder of its blend. The source states 0.1,
/// and completion admits its lanes within 1. Also the raised caches that the
/// reorder counts.
fn cache_tolerances(
    s: f64,
    stated: &std::collections::BTreeSet<(usize, usize)>,
) -> ([Option<f64>; 2], usize) {
    use crate::xt::carrier::pcurves::raise_cache_tolerances_for_completed_lanes;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(s);
        let tolerance = |ir: &CadIr| {
            ir.geometry.procedural_curves[0]
                .cache_fit_tolerance()
                .map(FitTolerance::get)
        };
        ir.geometry.procedural_curves[0]
            .set_cache_fit_tolerance(Some(0.1))
            .unwrap();
        let ledger = crate::xt::carrier::support_uv::CompletionLedger::default();
        ledger.require(
            &id!(ProceduralCurveId, "first-rail-construction"),
            FitTolerance::try_new(1.0).unwrap(),
        );
        let budget = super::super::GeometryWorkBudget::from_context(ctx, 1 << 24);
        budget
            .with_workers(1, || {
                raise_cache_tolerances_for_completed_lanes(&mut ir, &ledger, &budget)
            })
            .unwrap();
        let completed_with = tolerance(&ir);
        let mut completed = super::super::CompletedRailOrders::default();
        completed.record(
            &ir,
            (0, stated, 0),
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeMap::new(),
        );
        completed.hold_cache_checks(ledger.take_cache_checks());
        let orders =
            super::super::state_blend_supports_in_rail_order(ctx, &mut ir, &completed).unwrap();
        assert_eq!(orders.reordered, 1);
        assert_eq!(orders.cache_raises.unverified, 0);
        let caches = [completed_with, tolerance(&ir)];
        (caches, orders.cache_raises.missed)
    })
}

#[test]
fn a_cache_tolerance_follows_the_lanes_that_a_reordered_blend_moves() {
    let derived = std::collections::BTreeSet::new();
    let stated = std::collections::BTreeSet::from([(0, 1)]);
    assert_eq!(cache_tolerances(1.0, &derived), ([Some(1.0), Some(0.1)], 0));
    assert_eq!(cache_tolerances(0.0, &derived), ([Some(0.1), Some(0.1)], 0));
    assert_eq!(cache_tolerances(0.0, &stated), ([Some(0.1), Some(1.0)], 1));
}

/// The work that the raise of cache tolerances takes from its budget for a lane
/// 0.157 beside its curve, where the source states `tolerance`.
fn raise_work(tolerance: f64) -> usize {
    use crate::xt::carrier::pcurves::raise_cache_tolerances_for_completed_lanes;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = blend_with_a_completed_lane(-0.05);
        ir.geometry.procedural_curves[0]
            .set_cache_fit_tolerance(Some(tolerance))
            .unwrap();
        let ledger = crate::xt::carrier::support_uv::CompletionLedger::default();
        ledger.require(
            &id!(ProceduralCurveId, "first-rail-construction"),
            FitTolerance::try_new(1.0).unwrap(),
        );
        let budget = super::super::GeometryWorkBudget::from_context(ctx, 1 << 24);
        let raises = budget
            .with_workers(1, || {
                raise_cache_tolerances_for_completed_lanes(&mut ir, &ledger, &budget)
            })
            .unwrap();
        assert_eq!(raises.missed, usize::from(tolerance < 0.157));
        budget.consumed()
    })
}

#[test]
fn the_measurement_of_a_raised_tolerance_leaves_the_work_of_the_next_checks() {
    let reached = raise_work(0.2);
    assert!(reached > 0);
    assert_eq!(raise_work(0.1), reached);
}

#[test]
fn a_cache_tolerance_measures_a_lane_that_goes_past_the_section() {
    let past = 0.05;
    let distance = 2.0 * RADIUS * (past * std::f64::consts::FRAC_PI_4).sin();
    let (stated, missed) = cache_tolerances(-past, &std::collections::BTreeSet::new());
    assert_eq!(missed, 1);
    for tolerance in stated {
        let tolerance = tolerance.expect("a cache tolerance");
        assert!((tolerance - distance).abs() < 1.0e-9, "{tolerance}");
    }
}

/// Reorders the blend of [`blend_with_a_completed_lane`]`(0.0)`, whose
/// completed pcurve states `fit` and whose lanes completion derived under an
/// order that it took from `assumed`.
fn reorder_with_a_stated_fit(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    assumed: &std::collections::BTreeSet<String>,
    fit: f64,
) -> (CadIr, f64) {
    let (ir, fit, unconfirmed) = reorder_an_edge_on(ctx, assumed, fit, "first-rail", 0.0);
    assert_eq!(unconfirmed, 0);
    (ir, fit)
}

/// [`reorder_with_a_stated_fit`] for an edge that the statement puts on
/// `curve`, with its ends `off` away from the rail. The construction names no
/// surface on the other side, so that only distances tell the rail. Returns the fit that the
/// pcurve states, and the count of pcurves without a confirmed distance.
fn reorder_an_edge_on(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    assumed: &std::collections::BTreeSet<String>,
    fit: f64,
    curve: &str,
    off: f64,
) -> (CadIr, f64, usize) {
    use crate::xt::carrier::support_uv::DepartureStatement;
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::PcurveMetadata;

    let mut ir = blend_with_a_lane_beside(None, 0.0);
    let stated = PcurveMetadata::general(None, None, Some(FitTolerance::try_new(fit).unwrap()));
    ir.geometry.pcurves[0].metadata = stated.clone();
    let mut completed = super::super::CompletedRailOrders::default();
    completed.record(
        &ir,
        (0, &std::collections::BTreeSet::new(), 0),
        assumed,
        &std::collections::BTreeMap::new(),
    );
    completed.hold_departures(vec![(
        id!(cadmpeg_ir::ids::PcurveId, "section-pcurve"),
        DepartureStatement {
            curve: id!(CurveId, curve),
            surface: id!(SurfaceId, "blend"),
            interval: [0.0, 1.0],
            trimmed: false,
            edge_endpoints: [
                Point3::new(-off, RADIUS, 0.0),
                Point3::new(-off, RADIUS, 1.0),
            ],
            edge_tolerance: None,
            raised: 2.0 * RADIUS,
            stated,
        },
    )]);
    let reordered =
        super::super::state_blend_supports_in_rail_order(ctx, &mut ir, &completed).unwrap();
    assert_eq!(reordered.reordered, 1);
    let fit = ir.geometry.pcurves[0]
        .metadata
        .fit_tolerance()
        .expect("a fit tolerance")
        .get();
    (ir, fit, reordered.unconfirmed_pcurves)
}

#[test]
fn a_completed_pcurve_without_a_measured_distance_keeps_its_direction_and_states_its_bound() {
    crate::test_support::with_decode_context(|ctx| {
        let (ir, fit, unconfirmed) = reorder_an_edge_on(
            ctx,
            &std::collections::BTreeSet::new(),
            1.0e-3 * RADIUS,
            "no-curve",
            0.0,
        );
        assert_lanes_on_rail(&ir, 0.0);
        assert_eq!(fit, 2.0 * RADIUS);
        assert_eq!(unconfirmed, 1);
    });
}

#[test]
fn a_completed_pcurve_outside_its_bound_both_ways_keeps_its_direction_and_is_counted() {
    crate::test_support::with_decode_context(|ctx| {
        let off = 3.0 * RADIUS;
        let (ir, fit, unconfirmed) = reorder_an_edge_on(
            ctx,
            &std::collections::BTreeSet::new(),
            1.0e-3 * RADIUS,
            "first-rail",
            off,
        );
        assert_lanes_on_rail(&ir, 0.0);
        let expected = (off + RADIUS).hypot(RADIUS);
        assert!((fit - expected).abs() < 1.0e-3 * RADIUS, "{fit}");
        assert_eq!(unconfirmed, 1);
    });
}

#[test]
fn a_lane_that_was_reversed_with_its_blend_is_not_reversed_again() {
    crate::test_support::with_decode_context(|ctx| {
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        let bound = 2.0 * RADIUS;
        let (ir, fit) = reorder_with_a_stated_fit(ctx, &assumed, bound);
        assert_lanes_on_rail(&ir, 1.0);
        assert!(fit < 1.0e-3 * RADIUS, "{fit}");
        let (ir, fit, unconfirmed) = reorder_an_edge_on(ctx, &assumed, bound, "no-curve", 0.0);
        assert_lanes_on_rail(&ir, 1.0);
        assert_eq!((fit, unconfirmed), (bound, 1));
    });
}

#[test]
fn a_completed_pcurve_on_a_reordered_blend_states_its_distance_in_the_new_order() {
    crate::test_support::with_decode_context(|ctx| {
        let assumed = std::collections::BTreeSet::from([id!(SurfaceId, "blend").to_string()]);
        let (ir, fit) = reorder_with_a_stated_fit(ctx, &assumed, RADIUS * std::f64::consts::SQRT_2);
        assert_lanes_on_rail(&ir, 1.0);
        assert!(fit < 1.0e-3 * RADIUS, "{fit}");
    });
}

#[test]
fn a_completed_pcurve_that_the_new_order_moves_off_its_edge_is_reversed_with_its_lane() {
    crate::test_support::with_decode_context(|ctx| {
        let (ir, fit) =
            reorder_with_a_stated_fit(ctx, &std::collections::BTreeSet::new(), 1.0e-3 * RADIUS);
        assert_lanes_on_rail(&ir, 1.0);
        assert!(fit < 1.0e-3 * RADIUS, "{fit}");
    });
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
            .unwrap()
            .reordered,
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

        assert_eq!(reordered.reordered, 2);
        assert_eq!(reordered, serial_reordered);
        assert_eq!(
            parallel_ir.geometry.procedural_surfaces,
            serial_ir.geometry.procedural_surfaces
        );
    });
}

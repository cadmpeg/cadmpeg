// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the edges on a refined intersection chart.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::legacy_cache::{CacheContract, LegacyCache};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    BlendSurfacePayload, LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse,
    Point, Sense, Vertex,
};

use super::key;
use crate::xt::emitted::chart_refine::{REFINED_CHORD_LIMIT_MM, REFINED_CHORD_TOLERANCE_MM};
use crate::xt::emitted::project::site::{refine_intersection_charts, restate_refined_chart_edges};
use crate::xt::emitted::project::{BoundedChart, ProjectedBrep};

const RADIUS: f64 = 10.0;
/// The chordal error the chart states: above the sag of a chord over a
/// sixteenth turn of the circle.
const STATED_FIT_TOLERANCE: f64 = 0.2;
const REFINED_END_GAP: f64 = 1.0e-4;
/// The departure a refined polyline pcurve keeps from the circle: the sag of
/// a chord over a 256th turn, 10 · (1 − cos(π/256)) ≈ 7.5e-4, with margin.
const REFINED_PCURVE_DEPARTURE: f64 = 1.0e-3;

fn on_circle(angle: f64) -> Point3 {
    Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0)
}

fn computed_fields(brep: &ProjectedBrep) -> Vec<(&str, &str)> {
    brep.computed_fields
        .iter()
        .map(|(key, field)| (key.as_str(), *field))
        .collect()
}

fn charted_quarter_circle() -> ProjectedBrep {
    quarter_circle_charted_at([RADIUS; 9])
}

/// [`charted_quarter_circle`] with the chart points at `radii` from the axis.
fn quarter_circle_charted_at(radii: [f64; 9]) -> ProjectedBrep {
    let surface = |name: &str, geometry: SolvedSurfaceGeometry| {
        Surface::new(
            SurfaceId::mint(key(name)).unwrap(),
            SurfaceGeometry::Solved(geometry),
        )
    };
    let floor = surface(
        "floor",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    let tube = surface(
        "tube",
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
            .unwrap(),
        ),
    );
    let quarter = std::f64::consts::FRAC_PI_2;
    let angles: Vec<f64> = (0..=8)
        .map(|index| quarter * f64::from(index) / 8.0)
        .collect();
    let mut knots = vec![0.0];
    knots.extend(angles.iter().map(|angle| angle * RADIUS));
    knots.push(quarter * RADIUS);
    let chart = NurbsCurve::from_lanes(
        1,
        knots,
        angles
            .iter()
            .zip(radii)
            .map(|(angle, radius)| Point3::new(radius * angle.cos(), radius * angle.sin(), 0.0))
            .collect(),
        None,
        false,
    )
    .unwrap();
    let side = |surface: &Surface| IntcurveSupportSide {
        surface: Some(surface.id.clone()),
        ..IntcurveSupportSide::new()
    };
    let context = IntcurveSupportContext::try_new(
        [side(&floor), side(&tube)],
        [0.0, quarter * RADIUS],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    let construction = ProceduralCurveId::mint(key("meet")).unwrap();
    let curve = CurveId::mint(key("meet-curve")).unwrap();
    let mut brep = ProjectedBrep {
        surfaces: vec![floor, tube],
        ..ProjectedBrep::default()
    };
    brep.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: Some(LegacyCache::try_new(STATED_FIT_TOLERANCE).unwrap()),
        },
    ));
    brep.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
    ));
    let ends = [0.3, 1.1];
    for (index, angle) in ends.iter().enumerate() {
        let position = on_circle(*angle);
        brep.points.push(Point::new(
            PointId::mint(key(&format!("p{index}"))).unwrap(),
            FinitePoint3::new(position).unwrap(),
            None,
        ));
        brep.vertices.push(Vertex::new(
            VertexId::mint(key(&format!("v{index}"))).unwrap(),
            PointId::mint(key(&format!("p{index}"))).unwrap(),
        ));
    }
    brep.edges.push(Edge {
        ends: Some(EdgeEnds::new(
            VertexId::mint(key("v0")).unwrap(),
            VertexId::mint(key("v1")).unwrap(),
        )),
        tolerance: cadmpeg_ir::scalar::PositiveLength::new(STATED_FIT_TOLERANCE),
        ..Edge::new(
            EdgeId::mint(key("edge")).unwrap(),
            EdgeCarrier::new(
                Some(curve),
                Some([ends[0] * RADIUS + 0.01, ends[1] * RADIUS - 0.01]),
            )
            .unwrap(),
        )
    });
    brep
}

#[test]
fn an_edge_on_a_refined_chart_states_the_refined_tolerance() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut brep = charted_quarter_circle();
    let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();
    assert_eq!(refined.len(), 1);
    let chart_edges = [(EdgeId::mint(key("edge")).unwrap(), None)]
        .into_iter()
        .collect();
    restate_refined_chart_edges(&ctx, None, &mut brep, &refined, &chart_edges).unwrap();

    let stated = brep.procedural_curves[0]
        .cache_fit_tolerance()
        .unwrap()
        .get();
    assert!(stated <= REFINED_CHORD_TOLERANCE_MM, "{stated}");
    let edge = &brep.edges[0];
    let tolerance = edge.tolerance.unwrap().get();
    assert!(tolerance <= REFINED_END_GAP, "{tolerance}");
    let [start, end] = edge.param_range().unwrap().get();
    let geometry = &brep.curves[0].geometry;
    for (parameter, angle) in [(start, 0.3), (end, 1.1)] {
        let point = crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
            &ctx, geometry, parameter,
        ))
        .unwrap()
        .unwrap()
        .get();
        assert!(
            point.distance(on_circle(angle)) <= REFINED_END_GAP,
            "{point:?}"
        );
    }
    let edge = key("edge");
    assert_eq!(
        computed_fields(&brep),
        [(edge.as_str(), "carrier.param_range")]
    );
    // The ends are already where the refined chart puts them.
    brep.computed_fields.clear();
    restate_refined_chart_edges(&ctx, None, &mut brep, &refined, &chart_edges).unwrap();
    assert_eq!(computed_fields(&brep), []);
}

/// The fit tolerance of each chart that refinement replaces when the chart
/// point `index` is `distance` off the circle.
fn refined_with_point_off(index: usize, distance: f64, with_edge: bool) -> Vec<f64> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut radii = [RADIUS; 9];
    radii[index] += distance;
    let mut brep = quarter_circle_charted_at(radii);
    if !with_edge {
        brep.edges.clear();
    }
    refine_intersection_charts(&ctx, None, &mut brep)
        .unwrap()
        .into_iter()
        .map(|(_, tolerance)| tolerance)
        .collect()
}

// The edge runs from 0.3 to 1.1 radians: over point 4 and not over point 7.

#[test]
fn a_chart_stays_when_its_refinement_leaves_a_stored_point_under_an_edge() {
    let left = 2.0 * REFINED_CHORD_LIMIT_MM;
    assert!(refined_with_point_off(4, left, true).is_empty());
    assert_eq!(refined_with_point_off(7, left, true).len(), 1);
    assert!(refined_with_point_off(7, left, false).is_empty());
}

#[test]
fn an_off_support_chart_keeps_its_carrier_and_fit_tolerance() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for point in [0, 4, 8] {
        let mut radii = [RADIUS; 9];
        radii[point] += 2.0 * REFINED_CHORD_LIMIT_MM;
        let mut brep = quarter_circle_charted_at(radii);
        brep.edges.clear();
        let stored = brep.curves[0].clone();
        let construction = brep.procedural_curves[0].clone();

        let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();

        assert!(refined.is_empty(), "{point}");
        assert_eq!(brep.curves[0], stored, "{point}");
        assert_eq!(brep.procedural_curves[0], construction, "{point}");
    }
}

#[test]
fn a_refined_chart_states_its_distance_from_a_stored_point_under_an_edge() {
    let left = 0.5 * REFINED_CHORD_LIMIT_MM;
    let stated = refined_with_point_off(4, left, true);
    assert_eq!(stated.len(), 1);
    assert!(
        (stated[0] - left).abs() < REFINED_CHORD_TOLERANCE_MM,
        "{stated:?}"
    );
}

#[test]
fn an_edge_keeps_the_tolerance_its_record_states_above_the_refined_chart() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut brep = charted_quarter_circle();
    let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();
    let record = cadmpeg_ir::scalar::PositiveLength::new(STATED_FIT_TOLERANCE / 4.0);
    let chart_edges = [(EdgeId::mint(key("edge")).unwrap(), record)]
        .into_iter()
        .collect();
    restate_refined_chart_edges(&ctx, None, &mut brep, &refined, &chart_edges).unwrap();

    assert_eq!(brep.edges[0].tolerance, record);
}

fn floor_face_on_quarter_circle() -> ProjectedBrep {
    let mut brep = charted_quarter_circle();
    let quarter = std::f64::consts::FRAC_PI_2;
    let angles: Vec<f64> = (0..=8)
        .map(|index| quarter * f64::from(index) / 8.0)
        .collect();
    let mut knots = vec![0.0];
    knots.extend(angles.iter().map(|angle| angle * RADIUS));
    knots.push(quarter * RADIUS);
    let polyline = PcurveNurbs::new(
        1,
        knots,
        PcurveNurbsPoles::Polynomial {
            points: angles
                .iter()
                .map(|angle| Point2::new(RADIUS * angle.cos(), RADIUS * angle.sin()))
                .collect(),
        },
        false,
    )
    .unwrap();
    let face = FaceId::mint(key("floor-face")).unwrap();
    let lp = LoopId::mint(key("floor-loop")).unwrap();
    let coedge = CoedgeId::mint(key("floor-coedge")).unwrap();
    let pcurve = PcurveId::mint(key("floor-pcurve")).unwrap();
    brep.faces.push(Face::new(
        face.clone(),
        ShellId::mint(key("shell")).unwrap(),
        brep.surfaces[0].id.clone(),
        Sense::Forward,
        FaceLoops::unspecified(vec![lp.clone()]),
    ));
    brep.loops.push(Loop {
        id: lp.clone(),
        face,
        boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge.clone()], Vec::new()).unwrap()),
    });
    brep.coedges.push(Coedge {
        pcurves: vec![PcurveUse::new(pcurve.clone())],
        ..Coedge::new(
            coedge.clone(),
            lp,
            EdgeId::mint(key("edge")).unwrap(),
            coedge,
            Sense::Forward,
        )
    });
    brep.pcurves.push(Pcurve {
        id: pcurve,
        geometry: PcurveGeometry::Nurbs { nurbs: polyline },
        metadata: PcurveMetadata::general(
            None,
            None,
            Some(FitTolerance::try_new(STATED_FIT_TOLERANCE).unwrap()),
        ),
    });
    brep
}

#[track_caller]
fn assert_pcurve_refined_onto_chart(ctx: &DecodeContext<'_>, brep: &mut ProjectedBrep) {
    let refined = refine_intersection_charts(ctx, None, brep).unwrap();
    assert_eq!(refined.len(), 1);
    let chart_edges = [(EdgeId::mint(key("edge")).unwrap(), None)]
        .into_iter()
        .collect();
    assert_eq!(computed_fields(brep), []);
    let stated_fit = brep.pcurves[0].metadata.fit_tolerance();
    restate_refined_chart_edges(ctx, None, brep, &refined, &chart_edges).unwrap();

    let pcurve = &brep.pcurves[0];
    let on_pcurve: Vec<_> = computed_fields(brep)
        .into_iter()
        .filter(|(key, _)| *key == pcurve.id.as_str())
        .map(|(_, field)| field)
        .collect();
    let fit_moves = pcurve.metadata.fit_tolerance() != stated_fit;
    assert_eq!(
        on_pcurve,
        &["geometry", "metadata.form.fit_tolerance"][..=usize::from(fit_moves)]
    );
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("a B-spline pcurve");
    };
    let poles = nurbs.knots().as_slice().len() - usize::try_from(nurbs.degree()).unwrap() - 1;
    assert!(
        nurbs.degree() >= 3 || poles > 9,
        "deg={} poles={poles}",
        nurbs.degree()
    );
    let stated = pcurve.metadata.fit_tolerance().unwrap().get();
    assert!(stated <= REFINED_PCURVE_DEPARTURE, "{stated}");
    let span = std::f64::consts::FRAC_PI_2 * RADIUS;
    for sample in 0..=100 {
        let t = span * f64::from(sample) / 100.0;
        let uv = crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::pcurve_uv(
            ctx,
            &pcurve.geometry,
            t,
        ))
        .unwrap()
        .unwrap()
        .get();
        let off = (uv.u.hypot(uv.v) - RADIUS).abs();
        assert!(off <= stated, "{t}: {off}");
    }
}

#[test]
fn a_polyline_pcurve_on_a_refined_chart_is_refined_onto_it() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut brep = floor_face_on_quarter_circle();
    assert_pcurve_refined_onto_chart(&ctx, &mut brep);
}

#[test]
fn refinement_keeps_support_pcurves_within_their_endpoint_contract() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for offset in [0.0, 0.1] {
        let mut brep = floor_face_on_quarter_circle();
        let quarter = std::f64::consts::FRAC_PI_2;
        let angles: Vec<_> = (0..=8)
            .map(|index| quarter * f64::from(index) / 8.0)
            .collect();
        let mut knots = vec![0.0];
        knots.extend(angles.iter().map(|angle| angle * RADIUS));
        knots.push(quarter * RADIUS);
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                1,
                knots,
                PcurveNurbsPoles::Polynomial {
                    points: angles
                        .iter()
                        .map(|angle| {
                            Point2::new(RADIUS * angle.cos() + offset, RADIUS * angle.sin())
                        })
                        .collect(),
                },
                false,
            )
            .unwrap(),
        };
        brep.procedural_curves[0].edit_definition(|definition| {
            let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                panic!("unexpected branch");
            };
            context.set_unmapped_pcurve(0, Some(pcurve));
        });
        let stored = brep.curves[0].geometry.clone();
        let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();
        assert_eq!(refined.len(), usize::from(offset == 0.0));
        if offset != 0.0 {
            assert_eq!(brep.curves[0].geometry, stored);
            assert_eq!(
                brep.procedural_curves[0]
                    .cache_fit_tolerance()
                    .unwrap()
                    .get(),
                STATED_FIT_TOLERANCE,
            );
        }
        let ProceduralCurveDefinition::Intersection { context, .. } =
            brep.procedural_curves[0].definition()
        else {
            panic!("unexpected branch");
        };
        assert!(context.sides()[0].pcurve.is_some());
    }
}

#[test]
fn a_line_pcurve_with_understated_tolerance_is_refined_onto_the_chart() {
    use cadmpeg_ir::geometry::pcurve::LinePcurve;
    use cadmpeg_ir::math::Point2;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut brep = floor_face_on_quarter_circle();
    let span = std::f64::consts::FRAC_PI_2 * RADIUS;
    brep.pcurves[0].geometry = PcurveGeometry::Line(
        LinePcurve::try_new(
            Point2::new(RADIUS, 0.0),
            Point2::new(-RADIUS / span, RADIUS / span),
        )
        .unwrap(),
    );
    brep.pcurves[0].metadata = PcurveMetadata::general(
        None,
        cadmpeg_ir::scalar::FiniteVector::new([0.0, span]),
        Some(FitTolerance::try_new(REFINED_CHORD_TOLERANCE_MM).unwrap()),
    );

    assert_pcurve_refined_onto_chart(&ctx, &mut brep);
}

#[test]
fn a_copy_of_a_chart_past_its_end_refines_onto_the_same_supports() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut brep = charted_quarter_circle();
    let past = std::f64::consts::FRAC_PI_2 + 0.1;
    let angles: Vec<f64> = (0..=8)
        .map(|index| std::f64::consts::FRAC_PI_2 * f64::from(index) / 8.0)
        .chain([past])
        .collect();
    let mut knots = vec![0.0];
    knots.extend(angles.iter().map(|angle| angle * RADIUS));
    knots.push(past * RADIUS);
    let chart = NurbsCurve::from_lanes(
        1,
        knots,
        angles.iter().map(|angle| on_circle(*angle)).collect(),
        None,
        false,
    )
    .unwrap();
    let stored = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart));
    for name in ["copy", "unsupported", "plain"] {
        brep.curves.push(Curve::new(
            CurveId::mint(key(name)).unwrap(),
            stored.clone(),
        ));
    }
    let bounded = |second: &str| BoundedChart {
        supports: [
            SurfaceId::mint(key("floor")).unwrap(),
            SurfaceId::mint(key(second)).unwrap(),
        ],
        fit_tolerance: STATED_FIT_TOLERANCE,
    };
    brep.bounded_charts = [
        (CurveId::mint(key("copy")).unwrap(), bounded("tube")),
        (
            CurveId::mint(key("unsupported")).unwrap(),
            bounded("absent"),
        ),
    ]
    .into_iter()
    .collect();

    let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();

    assert_eq!(refined.len(), 2);
    assert_eq!(brep.curves[2].geometry, stored);
    assert_eq!(brep.curves[3].geometry, stored);
    let copy = &brep.curves[1].geometry;
    for sample in 0..=64 {
        let parameter = past * RADIUS * f64::from(sample) / 64.0;
        let point = crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
            &ctx, copy, parameter,
        ))
        .unwrap()
        .unwrap()
        .get();
        assert!(point.z.abs() <= REFINED_CHORD_TOLERANCE_MM, "{point:?}");
        assert!(
            (point.x.hypot(point.y) - RADIUS).abs() <= 2.0 * REFINED_CHORD_TOLERANCE_MM,
            "{point:?}"
        );
    }
    let end = crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
        &ctx,
        copy,
        past * RADIUS,
    ))
    .unwrap()
    .unwrap()
    .get();
    assert!(end.distance(on_circle(past)) <= REFINED_CHORD_TOLERANCE_MM);
}

/// A unit ball between the floor `z = 0` and a cylinder of radius 4 about the
/// z axis, and a ball of radius 1.5 between the floor and that ball's pipe,
/// inside its bend. The two pipes are tangent along the outer ball's contact,
/// a circle, which a polyline chart of three chords follows. Each spine is a
/// polyline of its circle of centres.
fn chart_on_two_tangent_blends(outer_first: bool) -> (ProjectedBrep, f64, f64) {
    const SMALL: f64 = 1.0;
    const LARGE: f64 = 1.5;
    const WALL: f64 = 4.0;
    // The inner centres lie at radius 5 and height 1. The outer centres touch
    // them from the floor: the centre distance 2.5 has the height part 0.5.
    let inner_ring = WALL + SMALL;
    let outer_ring = inner_ring - 6.0_f64.sqrt();
    let share = LARGE / (SMALL + LARGE);
    let contact_ring = outer_ring + (inner_ring - outer_ring) * share;
    let contact_height = LARGE + (SMALL - LARGE) * share;

    let polyline = |radius: f64, height: f64, angles: &[f64]| {
        let parameters: Vec<f64> = angles.iter().map(|angle| angle * radius).collect();
        let mut knots = vec![parameters[0]];
        knots.extend_from_slice(&parameters);
        knots.push(parameters[parameters.len() - 1]);
        NurbsCurve::from_lanes(
            1,
            knots,
            angles
                .iter()
                .map(|angle| Point3::new(radius * angle.cos(), radius * angle.sin(), height))
                .collect(),
            None,
            false,
        )
        .unwrap()
    };
    let spine_angles: Vec<f64> = (0..=8).map(|index| f64::from(index) * 0.2).collect();
    let solved = |name: &str, geometry: SolvedSurfaceGeometry| {
        Surface::new(
            SurfaceId::mint(key(name)).unwrap(),
            SurfaceGeometry::Solved(geometry),
        )
    };
    let floor = solved(
        "floor",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    let wall = solved(
        "wall",
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                WALL,
            )
            .unwrap(),
        ),
    );
    let (floor_id, wall_id) = (floor.id.clone(), wall.id.clone());
    let mut brep = ProjectedBrep {
        surfaces: vec![floor, wall],
        ..ProjectedBrep::default()
    };
    let inner = SurfaceId::mint(key("inner")).unwrap();
    let outer = SurfaceId::mint(key("outer")).unwrap();
    for (name, supports, radius, spine) in [
        (
            "inner",
            [&floor_id, &wall_id],
            SMALL,
            polyline(inner_ring, SMALL, &spine_angles),
        ),
        (
            "outer",
            [&floor_id, &inner],
            LARGE,
            polyline(outer_ring, LARGE, &spine_angles),
        ),
    ] {
        let spine_id = CurveId::mint(key(&format!("{name}-spine"))).unwrap();
        brep.curves.push(Curve::new(
            spine_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spine)),
        ));
        let construction = ProceduralSurfaceId::mint(key(&format!("{name}-blend"))).unwrap();
        let blend = BlendSurfacePayload::try_new(
            supports.map(|support| {
                Some(BlendSupport {
                    surface: support.clone(),
                    reversed: false,
                })
            }),
            Some(spine_id),
            BlendRadiusLaw::Constant {
                signed_radius: cadmpeg_ir::scalar::Length::new(radius).unwrap(),
            },
            BlendCrossSection::Circular,
            CacheContract::from_form(None),
        )
        .unwrap();
        brep.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Blend(blend),
            None,
        ));
        brep.surfaces.push(Surface::new(
            SurfaceId::mint(key(name)).unwrap(),
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        ));
    }
    let chart = polyline(contact_ring, contact_height, &[0.3, 0.63, 0.96, 1.29]);
    let range = [0.3 * contact_ring, 1.29 * contact_ring];
    let side = |surface: &SurfaceId| IntcurveSupportSide {
        surface: Some(surface.clone()),
        ..IntcurveSupportSide::new()
    };
    let mut sides = [side(&inner), side(&outer)];
    if outer_first {
        sides.reverse();
    }
    let context =
        IntcurveSupportContext::try_new(sides, range, [Vec::new(), Vec::new(), Vec::new()])
            .unwrap();
    let construction = ProceduralCurveId::mint(key("contact")).unwrap();
    brep.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: Some(LegacyCache::try_new(STATED_FIT_TOLERANCE).unwrap()),
        },
    ));
    brep.curves.push(Curve::new(
        CurveId::mint(key("contact-curve")).unwrap(),
        CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
    ));
    (brep, contact_ring, contact_height)
}

#[test]
fn a_chart_between_a_blend_and_the_blend_it_rolls_on_follows_the_contact() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for outer_first in [false, true] {
        let (mut brep, ring, height) = chart_on_two_tangent_blends(outer_first);
        let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();
        assert_eq!(refined.len(), 1, "{outer_first}");
        let geometry = &brep.curves[2].geometry;
        for step in 0..=60 {
            let parameter = ring * (0.3 + 0.99 * f64::from(step) / 60.0);
            let point = crate::xt::emitted::evaluate::finite(
                cadmpeg_ir::eval::decode::curve_point(&ctx, geometry, parameter),
            )
            .unwrap()
            .unwrap()
            .get();
            let miss = (point.x.hypot(point.y) - ring).hypot(point.z - height);
            assert!(miss <= REFINED_END_GAP, "{outer_first} {step}: {miss}");
        }
    }
}

/// States the cylinder about z that is the second surface of `brep` as a
/// surface with no solved cache: the linear sweep of its circle, or, for an
/// `offset`, the offset by that distance of the sweep of a smaller circle.
fn state_cylinder_as_sweep(brep: &mut ProjectedBrep, radius: f64, offset: Option<f64>) {
    let directrix = CurveId::mint(key("directrix")).unwrap();
    brep.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius - offset.unwrap_or(0.0),
            )
            .unwrap(),
        )),
    ));
    let mut state = |name: &str, definition: ProceduralSurfaceDefinition| {
        let construction = ProceduralSurfaceId::mint(key(name)).unwrap();
        brep.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            definition,
            None,
        ));
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        }
    };
    let sweep = state(
        "sweep",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 1.0))
                .unwrap(),
        ),
    );
    let Some(distance) = offset else {
        brep.surfaces[1].geometry = sweep;
        return;
    };
    let base = SurfaceId::mint(key("base")).unwrap();
    let offset = state(
        "offset",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            base.clone(),
            cadmpeg_ir::scalar::FiniteReal::new(distance).unwrap(),
        )),
    );
    brep.surfaces[1].geometry = offset;
    brep.surfaces.push(Surface::new(base, sweep));
}

#[test]
fn a_chart_on_a_linear_sweep_without_a_cache_follows_the_sweep() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for offset in [None, Some(2.0), Some(-2.0)] {
        let mut brep = charted_quarter_circle();
        state_cylinder_as_sweep(&mut brep, RADIUS, offset);
        let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();
        assert_eq!(refined.len(), 1, "{offset:?}");
        for step in 0..=60 {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(step) / 60.0;
            let point =
                crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
                    &ctx,
                    &brep.curves[0].geometry,
                    angle * RADIUS,
                ))
                .unwrap()
                .unwrap()
                .get();
            let miss = (point.x.hypot(point.y) - RADIUS).hypot(point.z);
            assert!(
                miss <= 2.0 * REFINED_CHORD_TOLERANCE_MM,
                "{offset:?} {step}: {miss}"
            );
        }
    }
}

#[test]
fn a_chart_between_blends_that_roll_on_a_linear_sweep_follows_the_contact() {
    const WALL: f64 = 4.0;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for offset in [None, Some(1.0)] {
        let (mut brep, ring, height) = chart_on_two_tangent_blends(true);
        state_cylinder_as_sweep(&mut brep, WALL, offset);
        let refined = refine_intersection_charts(&ctx, None, &mut brep).unwrap();
        assert_eq!(refined.len(), 1, "{offset:?}");
        for step in 0..=60 {
            let parameter = ring * (0.3 + 0.99 * f64::from(step) / 60.0);
            let point = crate::xt::emitted::evaluate::finite(
                cadmpeg_ir::eval::decode::curve_point(&ctx, &brep.curves[2].geometry, parameter),
            )
            .unwrap()
            .unwrap()
            .get();
            let miss = (point.x.hypot(point.y) - ring).hypot(point.z - height);
            assert!(miss <= REFINED_END_GAP, "{offset:?} {step}: {miss}");
        }
    }
}

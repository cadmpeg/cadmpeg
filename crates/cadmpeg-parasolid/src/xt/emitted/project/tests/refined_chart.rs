// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the edges on a refined intersection chart.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse,
    Point, Sense, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

use super::key;
use crate::xt::emitted::chart_refine::{REFINED_CHORD_LIMIT_MM, REFINED_CHORD_TOLERANCE_MM};
use crate::xt::emitted::project::site::{refine_intersection_charts, restate_refined_chart_edges};
use crate::xt::emitted::project::{BoundedChart, ProjectedBrep};

const RADIUS: f64 = 10.0;
/// The chordal error the chart states: above the sag of a chord over a
/// sixteenth turn of the circle.
const STATED_FIT_TOLERANCE: f64 = 0.2;
/// The gap a refined edge end may keep from its vertex.
const REFINED_END_GAP: f64 = 1.0e-4;
/// The departure a refined polyline pcurve keeps from the circle: the sag of
/// a chord over a 256th turn, 10 · (1 − cos(π/256)) ≈ 7.5e-4, with margin.
const REFINED_PCURVE_DEPARTURE: f64 = 1.0e-3;

fn on_circle(angle: f64) -> Point3 {
    Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0)
}

/// A floor and a cylinder about the z axis meeting on a circle, charted by a
/// polyline over a quarter turn at arc-length parameters, with one edge
/// between two vertices on the circle whose tolerance the chart raised.
fn charted_quarter_circle() -> ProjectedBrep {
    quarter_circle_charted_at([RADIUS; 9])
}

/// [`charted_quarter_circle`] with the chart points at `radii` from the axis.
fn quarter_circle_charted_at(radii: [f64; 9]) -> ProjectedBrep {
    let surface = |name: &str, geometry: SolvedSurfaceGeometry| Surface {
        id: SurfaceId::mint(key(name)).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(geometry),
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
        pcurve: None,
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
    brep.curves.push(Curve {
        id: curve.clone(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
    });
    let ends = [0.3, 1.1];
    for (index, angle) in ends.iter().enumerate() {
        let position = on_circle(*angle);
        brep.points.push(Point::new(
            PointId::mint(key(&format!("p{index}"))).unwrap(),
            FinitePoint3::new(position).unwrap(),
            None,
        ));
        brep.vertices.push(Vertex {
            id: VertexId::mint(key(&format!("v{index}"))).unwrap(),
            point: PointId::mint(key(&format!("p{index}"))).unwrap(),
            tolerance: None,
        });
    }
    // The ends lie a little off the arc-length parameters of the vertices,
    // as an edge range read on the stored chart does.
    brep.edges.push(Edge {
        id: EdgeId::mint(key("edge")).unwrap(),
        carrier: EdgeCarrier::new(
            Some(curve),
            Some([ends[0] * RADIUS + 0.01, ends[1] * RADIUS - 0.01]),
        )
        .unwrap(),
        ends: Some(EdgeEnds::new(
            VertexId::mint(key("v0")).unwrap(),
            VertexId::mint(key("v1")).unwrap(),
        )),
        tolerance: cadmpeg_ir::scalar::PositiveLength::new(STATED_FIT_TOLERANCE),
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
        let point = crate::xt::emitted::evaluate::curve_point(&ctx, geometry, parameter)
            .unwrap()
            .unwrap()
            .get();
        assert!(
            point.distance(on_circle(angle)) <= REFINED_END_GAP,
            "{point:?}"
        );
    }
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

/// The charted quarter circle with a floor face whose loop uses the edge
/// through the stored chart's polyline in the floor's parameters, stated to
/// `STATED_FIT_TOLERANCE`.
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
    brep.faces.push(Face {
        id: face.clone(),
        shell: ShellId::mint(key("shell")).unwrap(),
        surface: brep.surfaces[0].id.clone(),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![lp.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    brep.loops.push(Loop {
        id: lp.clone(),
        face,
        boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge.clone()], Vec::new()).unwrap()),
    });
    brep.coedges.push(Coedge {
        id: coedge.clone(),
        owner_loop: lp,
        edge: EdgeId::mint(key("edge")).unwrap(),
        radial_next: coedge,
        sense: Sense::Forward,
        pcurves: vec![PcurveUse {
            pcurve: pcurve.clone(),
            isoparametric: None,
            parameter_range: None,
        }],
        use_curve: None,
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

/// Refinement refines the one chart of `brep` and restates its edge. The face
/// pcurve becomes a B-spline that keeps to the quarter circle within its stated
/// tolerance.
#[track_caller]
fn assert_pcurve_refined_onto_chart(ctx: &DecodeContext<'_>, brep: &mut ProjectedBrep) {
    let refined = refine_intersection_charts(ctx, None, brep).unwrap();
    assert_eq!(refined.len(), 1);
    let chart_edges = [(EdgeId::mint(key("edge")).unwrap(), None)]
        .into_iter()
        .collect();
    restate_refined_chart_edges(ctx, None, brep, &refined, &chart_edges).unwrap();

    let pcurve = &brep.pcurves[0];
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
    // The refined pcurve passes the circle within its stated tolerance.
    let span = std::f64::consts::FRAC_PI_2 * RADIUS;
    for sample in 0..=100 {
        let t = span * f64::from(sample) / 100.0;
        let uv = crate::xt::emitted::evaluate::pcurve_uv(ctx, &pcurve.geometry, t)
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
    // Chord LinePcurve from (RADIUS, 0) to (0, RADIUS) over [0, FRAC_PI_2 * RADIUS],
    // stating REFINED_CHORD_TOLERANCE_MM even though its midpoint chord sag exceeds 2 mm.
    brep.pcurves[0].geometry = PcurveGeometry::Line(
        LinePcurve::try_new(
            Point2::new(RADIUS, 0.0),
            Point2::new(-RADIUS / span, RADIUS / span),
        )
        .unwrap(),
    );
    brep.pcurves[0].metadata = PcurveMetadata::general(
        None,
        cadmpeg_ir::units::FiniteVector::new([0.0, span]),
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
    // A trim past the end of the chart: one more stored point on the circle.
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
        brep.curves.push(Curve {
            id: CurveId::mint(key(name)).unwrap(),
            parameter_range: None,
            source_object: None,
            geometry: stored.clone(),
        });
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

    // The chart itself and its copy.
    assert_eq!(refined.len(), 2);
    assert_eq!(brep.curves[2].geometry, stored);
    assert_eq!(brep.curves[3].geometry, stored);
    let copy = &brep.curves[1].geometry;
    for sample in 0..=64 {
        let parameter = past * RADIUS * f64::from(sample) / 64.0;
        let point = crate::xt::emitted::evaluate::curve_point(&ctx, copy, parameter)
            .unwrap()
            .unwrap()
            .get();
        assert!(point.z.abs() <= REFINED_CHORD_TOLERANCE_MM, "{point:?}");
        assert!(
            (point.x.hypot(point.y) - RADIUS).abs() <= 2.0 * REFINED_CHORD_TOLERANCE_MM,
            "{point:?}"
        );
    }
    let end = crate::xt::emitted::evaluate::curve_point(&ctx, copy, past * RADIUS)
        .unwrap()
        .unwrap()
        .get();
    assert!(end.distance(on_circle(past)) <= REFINED_CHORD_TOLERANCE_MM);
}

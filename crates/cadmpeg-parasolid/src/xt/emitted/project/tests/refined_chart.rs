// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the edges on a refined intersection chart.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, ProceduralCurveId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::units::FinitePoint3;

use crate::xt::emitted::chart_refine::REFINED_CHORD_TOLERANCE_MM;
use crate::xt::emitted::project::site::{refine_intersection_charts, restate_refined_chart_edges};
use crate::xt::emitted::project::ProjectedBrep;

const RADIUS: f64 = 10.0;
/// The chordal error the chart states: above the sag of a chord over a
/// sixteenth turn of the circle.
const STATED_FIT_TOLERANCE: f64 = 0.2;
/// The gap a refined edge end may keep from its vertex.
const REFINED_END_GAP: f64 = 1.0e-4;

fn key(name: &str) -> String {
    format!("test:model:entity#synthetic:{name}")
}

fn on_circle(angle: f64) -> Point3 {
    Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0)
}

/// A floor and a cylinder about the z axis meeting on a circle, charted by a
/// polyline over a quarter turn at arc-length parameters, with one edge
/// between two vertices on the circle whose tolerance the chart raised.
fn charted_quarter_circle() -> ProjectedBrep {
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
        angles.iter().map(|angle| on_circle(*angle)).collect(),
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
    restate_refined_chart_edges(&ctx, &mut brep, &refined, &chart_edges).unwrap();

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
    restate_refined_chart_edges(&ctx, &mut brep, &refined, &chart_edges).unwrap();

    assert_eq!(brep.edges[0].tolerance, record);
}

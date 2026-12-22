// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the support and coedge pcurves on a blend that receives a
//! cache.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse,
    Point, Sense, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

use crate::xt::emitted::project::site::{transfer_charted_blend_pcurves, DroppedBlendPcurves};
use crate::xt::emitted::project::ProjectedBrep;

const EPS_PARAMETER: f64 = 1.0e-9;

fn key(name: &str) -> String {
    format!("test:model:entity#synthetic:{name}")
}

/// A blend whose cache is the square `0 <= x, y <= 10` of the floor `z = 0`
/// at `(u, v) = (x / 10, y / 10)`, and an intersection charted along
/// `y = 5` at the chart's `x`, whose `z` at `x = 5` is `lift`. The support
/// pcurve on the blend states the blend's own parameters.
fn charted_blend(lift: f64) -> ProjectedBrep {
    let (brep, _) = charted_blend_with_native(lift);
    brep
}

/// [`charted_blend`] and the support pcurve it states in the blend's own
/// parameters.
fn charted_blend_with_native(lift: f64) -> (ProjectedBrep, PcurveNurbs) {
    let cache = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
            ],
        },
        false,
    )
    .unwrap();
    let blend = Surface {
        id: SurfaceId::mint(key("blend")).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Procedural {
            construction: ProceduralSurfaceId::mint(key("blend-construction")).unwrap(),
            cache: Some(SolvedSurfaceGeometry::Nurbs(cache)),
        },
    };
    let chart = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 5.0, 10.0, 10.0],
        vec![
            Point3::new(0.0, 5.0, 0.0),
            Point3::new(5.0, 5.0, lift),
            Point3::new(10.0, 5.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let native = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 5.0, 10.0, 10.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                Point2::new(7.0, 0.0),
                Point2::new(7.0, 1.0),
                Point2::new(7.0, 2.0),
            ],
        },
        false,
    )
    .unwrap();
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: Some(blend.id.clone()),
                pcurve: Some(SupportPcurve::from(PcurveGeometry::Nurbs {
                    nurbs: native.clone(),
                })),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 10.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    let construction = ProceduralCurveId::mint(key("meet")).unwrap();
    let mut brep = ProjectedBrep {
        surfaces: vec![blend],
        ..ProjectedBrep::default()
    };
    brep.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: Some(LegacyCache::try_new(1.0e-6).unwrap()),
        },
    ));
    brep.curves.push(Curve {
        id: CurveId::mint(key("meet-curve")).unwrap(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
    });
    (brep, native)
}

/// [`charted_blend`] with a face on the blend whose one coedge runs along the
/// intersection from `(0, 5, 0)` to `(10, 5, 0)` and holds the support
/// pcurve as its FIN pcurve.
fn charted_blend_face(lift: f64) -> ProjectedBrep {
    let (mut brep, native) = charted_blend_with_native(lift);
    let face = FaceId::mint(key("face")).unwrap();
    let lp = LoopId::mint(key("loop")).unwrap();
    let coedge = CoedgeId::mint(key("coedge")).unwrap();
    let edge = EdgeId::mint(key("edge")).unwrap();
    let pcurve = PcurveId::mint(key("fin-pcurve")).unwrap();
    let vertices = [0.0, 10.0].map(|x| {
        let point = PointId::mint(key(&format!("point-{x}"))).unwrap();
        brep.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(Point3::new(x, 5.0, 0.0)).unwrap(),
            None,
        ));
        let vertex = VertexId::mint(key(&format!("vertex-{x}"))).unwrap();
        brep.vertices.push(Vertex {
            id: vertex.clone(),
            point,
            tolerance: None,
        });
        vertex
    });
    let [start, end] = vertices;
    brep.faces.push(Face {
        non_boundary_wires: Vec::new(),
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
    brep.edges.push(Edge {
        id: edge.clone(),
        carrier: EdgeCarrier::new(Some(brep.curves[0].id.clone()), Some([0.0, 10.0])).unwrap(),
        ends: Some(EdgeEnds::new(start, end)),
        tolerance: None,
    });
    brep.coedges.push(Coedge {
        id: coedge.clone(),
        owner_loop: lp,
        edge,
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
        geometry: PcurveGeometry::Nurbs { nurbs: native },
        metadata: PcurveMetadata::general(None, None, None),
    });
    brep
}

fn transfer(brep: &mut ProjectedBrep) -> usize {
    transfer_all(brep).support
}

fn transfer_all(brep: &mut ProjectedBrep) -> DroppedBlendPcurves {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let recharted = brep
        .surfaces
        .iter()
        .map(|surface| surface.id.clone())
        .collect();
    transfer_charted_blend_pcurves(&ctx, brep, &recharted).unwrap()
}

fn support_pcurve(brep: &ProjectedBrep) -> Option<PcurveGeometry> {
    let ProceduralCurveDefinition::Intersection { context, .. } =
        brep.procedural_curves[0].definition()
    else {
        panic!("an intersection");
    };
    context.sides()[0]
        .pcurve
        .as_ref()
        .map(|pcurve| pcurve.geometry.clone())
}

#[test]
fn a_support_pcurve_on_a_cached_blend_moves_to_the_cache_parameters() {
    let mut brep = charted_blend(0.0);
    assert_eq!(transfer(&mut brep), 0);
    let Some(PcurveGeometry::Nurbs { nurbs }) = support_pcurve(&brep) else {
        panic!("the support pcurve stays");
    };
    let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
        panic!("a polynomial pcurve");
    };
    for (pole, expected) in points.iter().zip([[0.0, 0.5], [0.5, 0.5], [1.0, 0.5]]) {
        let pole = pole.get();
        assert!((pole.u - expected[0]).abs() <= EPS_PARAMETER, "{pole:?}");
        assert!((pole.v - expected[1]).abs() <= EPS_PARAMETER, "{pole:?}");
    }
    assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 5.0, 10.0, 10.0]);
}

#[test]
fn a_support_pcurve_whose_chart_leaves_the_cache_is_removed() {
    let mut brep = charted_blend(1.0);
    assert_eq!(transfer(&mut brep), 1);
    assert!(support_pcurve(&brep).is_none());
}

#[test]
fn a_coedge_pcurve_on_a_cached_blend_moves_to_the_cache_parameters() {
    let mut brep = charted_blend_face(0.0);
    assert_eq!(
        transfer_all(&mut brep),
        DroppedBlendPcurves {
            support: 0,
            coedges: 0
        }
    );
    assert_eq!(brep.coedges[0].pcurves.len(), 1);
    let used = &brep.coedges[0].pcurves[0].pcurve;
    let pcurve = brep
        .pcurves
        .iter()
        .find(|pcurve| &pcurve.id == used)
        .expect("the coedge pcurve stays");
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("a B-spline pcurve");
    };
    let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
        panic!("a polynomial pcurve");
    };
    for (pole, expected) in points.iter().zip([[0.0, 0.5], [0.5, 0.5], [1.0, 0.5]]) {
        let pole = pole.get();
        assert!((pole.u - expected[0]).abs() <= EPS_PARAMETER, "{pole:?}");
        assert!((pole.v - expected[1]).abs() <= EPS_PARAMETER, "{pole:?}");
    }
    assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 5.0, 10.0, 10.0]);
}

#[test]
fn a_coedge_pcurve_whose_edge_curve_leaves_the_cache_is_counted_and_removed() {
    let mut brep = charted_blend_face(1.0);
    assert_eq!(
        transfer_all(&mut brep),
        DroppedBlendPcurves {
            support: 1,
            coedges: 1
        }
    );
    assert!(brep.coedges[0].pcurves.is_empty());
    assert!(brep.pcurves.is_empty());
}

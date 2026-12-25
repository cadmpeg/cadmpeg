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

use super::{key, with_decode_context, DerivedPassPolicy};
use crate::xt::emitted::project::site::{transfer_charted_blend_pcurves, DroppedBlendPcurves};
use crate::xt::emitted::project::{
    derive_nurbs_isoparametric_pcurves_with_lookup, BrepArenas, BrepLookup, ProjectedBrep,
};

const EPS_PARAMETER: f64 = 1.0e-9;

fn charted_blend(lift: f64) -> ProjectedBrep {
    let (brep, _) = charted_blend_with_native(lift);
    brep
}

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

/// The edge runs over a part of the chart of its curve, so its ends are the
/// images of the pcurve at the ends of the edge interval, not of the pcurve.
#[test]
fn a_coedge_pcurve_of_an_edge_inside_its_chart_stays() {
    // The chart leaves the cache by `lift`, which its own tolerance admits.
    for (lift, kept) in [(0.0, 1), (5.0e-3, 0)] {
        let mut brep = edge_inside_its_chart(lift);
        assert_eq!(transfer_all(&mut brep).coedges, 1 - kept);
        assert_eq!(brep.coedges[0].pcurves.len(), kept);
    }
}

/// The pcurves derived for the coedge of `brep` once it holds none, with its
/// blend as a solved surface and the edge ending at `end`.
fn derived_pcurves(mut brep: ProjectedBrep, end: Point3, tolerance: Option<f64>) -> Vec<Pcurve> {
    let SurfaceGeometry::Procedural { cache, .. } = &mut brep.surfaces[0].geometry else {
        panic!("a cached blend");
    };
    brep.surfaces[0].geometry = SurfaceGeometry::Solved(cache.take().unwrap());
    brep.coedges[0].pcurves.clear();
    let vertex = FinitePoint3::new(end).unwrap();
    brep.points[1] = Point::new(brep.points[1].id.clone(), vertex, None);
    brep.edges[0].tolerance = tolerance.and_then(cadmpeg_ir::scalar::PositiveLength::new);
    let derived = with_decode_context(|ctx| {
        derive_nurbs_isoparametric_pcurves_with_lookup(
            ctx,
            None,
            &BrepLookup::new(BrepArenas::of(&brep)),
            &brep.coedges,
            &DerivedPassPolicy,
            crate::xt::identity::XtScopeRole::Stream(0),
            ("nurbs-surface-cache:", "nurbs-isoparametric:"),
        )
        .unwrap()
        .derived
    });
    derived.into_iter().map(|record| record.pcurve).collect()
}

/// An edge without a pcurve on a part of a stored chart takes the image of
/// that part, where the image lies within the tolerance of the edge.
#[test]
fn an_edge_inside_a_stored_chart_derives_a_pcurve_within_its_tolerance() {
    // The vertex is on the surface, beside the chord of the chart.
    let end = Point3::new(7.0, 5.0, 0.0);
    let derived = |lift, tolerance| derived_pcurves(edge_inside_its_chart(lift), end, tolerance);
    assert!(derived(5.0e-3, None).is_empty());
    for (lift, tolerance) in [(0.0, None), (5.0e-3, Some(1.0e-2))] {
        let derived = derived(lift, tolerance);
        let [pcurve] = derived.as_slice() else {
            panic!("one derived pcurve");
        };
        let range = pcurve.parameter_range().expect("a range");
        assert_eq!(range.get(), [0.0, 7.0]);
    }
}

/// The refined chart is the cubic `y = 5 + 9 t (1 - t)` over `x = 10 t`. Its
/// chords leave it by far more than the tolerance of the edge.
#[test]
fn an_edge_on_a_refined_chart_derives_a_pcurve_that_follows_it() {
    // The refinement leaves the chart beside its supports by less than the
    // linear resolution.
    let beside = 5.0e-6;
    let mut brep = edge_inside_its_chart(0.0);
    let poles = [
        (0.0, 5.0),
        (10.0 / 3.0, 8.0),
        (20.0 / 3.0, 8.0),
        (10.0, 5.0),
    ];
    let refined = NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 10.0, 10.0, 10.0, 10.0],
        poles.map(|(x, y)| Point3::new(x, y, beside)).to_vec(),
        None,
        false,
    )
    .unwrap();
    let CurveGeometry::Procedural { cache, .. } = &mut brep.curves[0].geometry else {
        panic!("a charted intersection");
    };
    *cache = Some(SolvedCurveGeometry::Nurbs(refined));
    let derived = derived_pcurves(brep, Point3::new(7.0, 6.89, 0.0), None);
    let [pcurve] = derived.as_slice() else {
        panic!("one derived pcurve");
    };
    assert!(pcurve
        .fit_tolerance()
        .is_some_and(|fit| fit.get() <= 1.0e-5));
}

/// [`charted_blend_face`] whose chart states a tolerance of 0.01 mm and whose
/// edge ends at `(7, 5)`.
fn edge_inside_its_chart(lift: f64) -> ProjectedBrep {
    let mut brep = charted_blend_face(lift);
    brep.procedural_curves[0]
        .require_cache_fit_tolerance(
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(1.0e-2).unwrap(),
        )
        .unwrap();
    let point = Point3::new(7.0, 5.0, 0.6 * lift);
    brep.points[1] = Point::new(
        brep.points[1].id.clone(),
        FinitePoint3::new(point).unwrap(),
        None,
    );
    let curve = Some(brep.curves[0].id.clone());
    brep.edges[0].carrier = EdgeCarrier::new(curve, Some([0.0, 7.0])).unwrap();
    brep
}

/// A curve without a solved form, such as the curve of a FIN pcurve, moves no
/// pole. The pcurve stays where it reaches the vertices on the cache as it is.
#[test]
fn a_coedge_pcurve_without_a_solved_edge_curve_stays_where_it_reaches_the_vertices() {
    for (moves, coedges) in [(true, 0), (false, 1)] {
        let mut brep = charted_blend_face(0.0);
        if moves {
            transfer(&mut brep);
        }
        let CurveGeometry::Procedural { cache, .. } = &mut brep.curves[0].geometry else {
            panic!("a charted intersection");
        };
        *cache = None;
        assert_eq!(transfer_all(&mut brep).coedges, coedges);
    }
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

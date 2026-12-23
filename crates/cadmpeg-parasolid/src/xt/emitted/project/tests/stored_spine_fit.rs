// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the rolling-ball fit along the stored chart of a refined
//! spine.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralSurfaceId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::xt::emitted::project::site::{
    complete_blend_surface_caches, BlendCacheIssue, StoredSpineCharts,
};
use crate::xt::emitted::project::ProjectedBrep;

fn key(name: &str) -> String {
    format!("test:model:entity#synthetic:{name}")
}

fn plane(name: &str, normal: Vector3) -> Surface {
    Surface {
        id: SurfaceId::mint(key(name)).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    }
}

/// A degree-one chart through `points` at the parameters `0, 10, ...`.
pub(super) fn chart(points: &[Point3]) -> SolvedCurveGeometry {
    let mut knots = vec![0.0];
    knots.extend((0..points.len()).map(|index| 10.0 * f64::from(u32::try_from(index).unwrap())));
    knots.push(*knots.last().unwrap());
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(1, knots, points.to_vec(), None, false).unwrap(),
    )
}

/// The centre of the unit ball between the floor `z = 0` and the pipe of
/// radius 5 about the line `y = 0, z = 6`, at `x`.
pub(super) fn centre(x: f64) -> Point3 {
    Point3::new(x, 11.0_f64.sqrt(), 1.0)
}

/// A unit blend surface between the floor `z = 0` and the pipe of radius 5
/// about the line `y = 0, z = 6`, whose spine is `spine`, with no face.
pub(super) fn bare_corner_blend(spine: SolvedCurveGeometry) -> (ProjectedBrep, CurveId) {
    let floor = plane("floor", Vector3::new(0.0, 0.0, 1.0));
    let wall = Surface {
        id: SurfaceId::mint(key("pipe")).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 6.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
    };
    let spine_id = CurveId::mint(key("spine")).unwrap();
    let construction = ProceduralSurfaceId::mint(key("blend-construction")).unwrap();
    let blend = BlendSurfacePayload::try_new(
        [&floor.id, &wall.id].map(|support| {
            Some(BlendSupport {
                surface: support.clone(),
                reversed: false,
            })
        }),
        Some(spine_id.clone()),
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
        },
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .unwrap();
    let surface = SurfaceId::mint(key("blend")).unwrap();
    let mut brep = ProjectedBrep {
        surfaces: vec![
            floor,
            wall,
            Surface {
                id: surface.clone(),
                source_object: None,
                geometry: SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            },
        ],
        ..ProjectedBrep::default()
    };
    brep.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    brep.curves.push(Curve {
        id: spine_id.clone(),
        geometry: CurveGeometry::Solved(spine),
        parameter_range: None,
        source_object: None,
    });
    (brep, spine_id)
}

/// The corners of a face on the blend over `low <= x <= high`: on its two
/// contact lines at its end sections. `side` is `1.0` on the blend and `-1.0`
/// on its image in the plane `y = 0`, which the spine does not run along.
pub(super) fn corners([low, high]: [f64; 2], side: f64) -> [Point3; 4] {
    let on_pipe = |x: f64| {
        let toward = centre(x).vector_from(Point3::new(x, 0.0, 6.0));
        Point3::new(x, side * toward.y * 5.0 / 6.0, 6.0 + toward.z * 5.0 / 6.0)
    };
    let on_floor = |x: f64| Point3::new(x, side * centre(x).y, 0.0);
    [on_floor(low), on_floor(high), on_pipe(high), on_pipe(low)]
}

/// Add to the last surface of `brep` a face bounded by the contact lines and
/// the chords of the end sections at `corners([low, high], side)`.
pub(super) fn add_face(brep: &mut ProjectedBrep, name: &str, [low, high]: [f64; 2], side: f64) {
    let corners = corners([low, high], side);
    let surface = brep.surfaces.last().unwrap().id.clone();
    let vertices: Vec<_> = corners
        .iter()
        .enumerate()
        .map(|(index, corner)| {
            let point = PointId::mint(key(&format!("{name}-point-{index}"))).unwrap();
            brep.points.push(Point::new(
                point.clone(),
                FinitePoint3::new(*corner).unwrap(),
                None,
            ));
            let vertex = VertexId::mint(key(&format!("{name}-vertex-{index}"))).unwrap();
            brep.vertices.push(Vertex {
                id: vertex.clone(),
                point,
                tolerance: None,
            });
            vertex
        })
        .collect();
    let face = FaceId::mint(key(&format!("{name}-face"))).unwrap();
    let lp = LoopId::mint(key(&format!("{name}-loop"))).unwrap();
    let mut coedges = Vec::new();
    for index in 0..4 {
        let (start, end) = (corners[index], corners[(index + 1) % 4]);
        let chord = end.vector_from(start);
        let curve = CurveId::mint(key(&format!("{name}-edge-curve-{index}"))).unwrap();
        brep.curves.push(Curve {
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                FinitePoint3::new(start).unwrap(),
                UnitVector3::normalized(chord).unwrap(),
            ))),
            parameter_range: None,
            source_object: None,
        });
        let edge = EdgeId::mint(key(&format!("{name}-edge-{index}"))).unwrap();
        brep.edges.push(Edge {
            id: edge.clone(),
            carrier: EdgeCarrier::new(Some(curve), Some([0.0, chord.norm()])).unwrap(),
            ends: Some(EdgeEnds::new(
                vertices[index].clone(),
                vertices[(index + 1) % 4].clone(),
            )),
            tolerance: None,
        });
        let coedge = CoedgeId::mint(key(&format!("{name}-coedge-{index}"))).unwrap();
        brep.coedges.push(Coedge {
            id: coedge.clone(),
            owner_loop: lp.clone(),
            edge,
            radial_next: coedge.clone(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
        coedges.push(coedge);
    }
    brep.faces.push(Face {
        id: face.clone(),
        shell: ShellId::mint(key("shell")).unwrap(),
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![lp.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    brep.loops.push(Loop {
        id: lp,
        face,
        boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).unwrap()),
    });
}

/// A [`bare_corner_blend`] with one face over `0 <= x <= 10`.
fn corner_blend(spine: SolvedCurveGeometry) -> (ProjectedBrep, CurveId) {
    let (mut brep, spine_id) = bare_corner_blend(spine);
    add_face(&mut brep, "face", [0.0, 10.0], 1.0);
    (brep, spine_id)
}

fn unsolved(brep: &mut ProjectedBrep, stored: &StoredSpineCharts) -> bool {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let caches = complete_blend_surface_caches(&ctx, None, brep, stored).unwrap();
    caches
        .issues
        .iter()
        .any(|issue| matches!(issue, BlendCacheIssue::Unsolved { .. }))
}

#[test]
fn a_rolling_ball_that_fails_on_a_refined_spine_rolls_along_its_stored_chart() {
    // The current spine has collapsed onto the centre at x = 5, so the
    // face's vertices span no interval of it; the stored chart, in the same
    // parameters, runs along the centres.
    let collapsed = chart(&[centre(5.0), centre(5.0)]);
    let stored = chart(&[centre(0.0), centre(10.0)]);
    let (mut without, _) = corner_blend(collapsed.clone());
    assert!(unsolved(&mut without, &StoredSpineCharts::new()));
    let (mut with, spine) = corner_blend(collapsed);
    let charts = StoredSpineCharts::from([(spine, CurveGeometry::Solved(stored))]);
    assert!(!unsolved(&mut with, &charts));
    let blend = with
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str().ends_with(":blend"));
    assert!(matches!(
        blend.map(|surface| &surface.geometry),
        Some(SurfaceGeometry::Procedural { cache: Some(_), .. })
    ));
}

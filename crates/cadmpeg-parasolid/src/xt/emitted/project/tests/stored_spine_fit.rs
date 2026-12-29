// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the rolling-ball fit along the stored chart of a refined
//! spine.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, LineCurve};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{BlendSurfacePayload, LinearSweepSurfaceConstruction};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralSurfaceId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};

use super::{key, plane};
use crate::xt::emitted::project::site::{
    complete_blend_surface_caches, BlendCacheIssue, StoredSpineCharts,
};
use crate::xt::emitted::project::ProjectedBrep;

pub(super) fn chart(points: &[Point3]) -> SolvedCurveGeometry {
    let mut knots = vec![0.0];
    knots.extend((0..points.len()).map(|index| 10.0 * f64::from(u32::try_from(index).unwrap())));
    knots.push(*knots.last().unwrap());
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(1, knots, points.to_vec(), None, false).unwrap(),
    )
}

pub(super) fn centre(x: f64) -> Point3 {
    Point3::new(x, 11.0_f64.sqrt(), 1.0)
}

pub(super) fn bare_corner_blend(spine: SolvedCurveGeometry) -> (ProjectedBrep, CurveId) {
    let floor = plane("floor", Vector3::new(0.0, 0.0, 1.0));
    let wall = Surface::new(
        SurfaceId::mint(key("pipe")).unwrap(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 6.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
    );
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
            Surface::new(
                surface.clone(),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ),
        ],
        ..ProjectedBrep::default()
    };
    brep.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    brep.curves
        .push(Curve::new(spine_id.clone(), CurveGeometry::Solved(spine)));
    (brep, spine_id)
}

pub(super) fn corners([low, high]: [f64; 2], side: f64) -> [Point3; 4] {
    let on_pipe = |x: f64| {
        let toward = centre(x).vector_from(Point3::new(x, 0.0, 6.0));
        Point3::new(x, side * toward.y * 5.0 / 6.0, 6.0 + toward.z * 5.0 / 6.0)
    };
    let on_floor = |x: f64| Point3::new(x, side * centre(x).y, 0.0);
    [on_floor(low), on_floor(high), on_pipe(high), on_pipe(low)]
}

pub(super) fn add_face(brep: &mut ProjectedBrep, name: &str, span: [f64; 2], side: f64) {
    add_face_over(brep, name, corners(span, side));
}

pub(super) fn add_face_over(brep: &mut ProjectedBrep, name: &str, corners: [Point3; 4]) {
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
            brep.vertices.push(Vertex::new(vertex.clone(), point));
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
        brep.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                FinitePoint3::new(start).unwrap(),
                UnitVector3::normalized(chord).unwrap(),
            ))),
        ));
        let edge = EdgeId::mint(key(&format!("{name}-edge-{index}"))).unwrap();
        brep.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                vertices[index].clone(),
                vertices[(index + 1) % 4].clone(),
            )),
            ..Edge::new(
                edge.clone(),
                EdgeCarrier::new(Some(curve), Some([0.0, chord.norm()])).unwrap(),
            )
        });
        let coedge = CoedgeId::mint(key(&format!("{name}-coedge-{index}"))).unwrap();
        brep.coedges.push(Coedge::new(
            coedge.clone(),
            lp.clone(),
            edge,
            coedge.clone(),
            Sense::Forward,
        ));
        coedges.push(coedge);
    }
    brep.faces.push(Face::new(
        face.clone(),
        ShellId::mint(key("shell")).unwrap(),
        surface,
        Sense::Forward,
        FaceLoops::unspecified(vec![lp.clone()]),
    ));
    brep.loops.push(Loop {
        id: lp,
        face,
        boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).unwrap()),
    });
}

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

/// The ball touches the floor at y = sqrt(11) from x = 0 to 10. The floor is a
/// sweep along x whose section starts at `start`, and its face has vertices
/// from x = 4 to 6 alone.
#[test]
fn a_ball_rolls_on_a_swept_wall_past_its_section_and_the_vertices_of_its_face() {
    for start in [0.0, 3.5] {
        let (mut brep, _) = corner_blend(chart(&[centre(0.0), centre(10.0)]));
        let directrix = CurveId::mint(key("section")).unwrap();
        let section = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(5.0, start, 0.0), Point3::new(5.0, 9.0, 0.0)],
            None,
            false,
        )
        .unwrap();
        brep.curves.push(Curve::new(
            directrix.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(section)),
        ));
        let construction = ProceduralSurfaceId::mint(key("sweep-construction")).unwrap();
        brep.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::LinearSweep(
                LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            ),
            None,
        ));
        brep.surfaces[0].geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
        let floor = brep.surfaces[0].id.clone();
        add_face(&mut brep, "floor-face", [4.0, 6.0], 1.0);
        brep.faces.last_mut().unwrap().surface = floor;
        assert!(!unsolved(&mut brep, &StoredSpineCharts::new()));
        let blend = brep
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str().ends_with(":blend"));
        let Some(SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(cache)),
            ..
        }) = blend.map(|surface| &surface.geometry)
        else {
            panic!("a solved cache");
        };
        for section in cache.pole_grid().raw_points() {
            let contact =
                |point: Point3| point.distance(Point3::new(point.x, 11.0_f64.sqrt(), 0.0));
            let miss = contact(section[0]).min(contact(section[section.len() - 1]));
            assert!(miss < 1.0e-5, "{start} {section:?}");
        }
    }
}

/// The floor is the offset of a swept wall one unit below it. No face lies on
/// that wall. The normal of the sweep points down, so the floor is at -1.
#[test]
fn a_ball_rolls_on_the_offset_of_a_swept_wall_without_a_face() {
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;

    for (distance, on_the_floor) in [(-1.0, true), (1.0, false)] {
        let (mut brep, _) = corner_blend(chart(&[centre(0.0), centre(10.0)]));
        // The straight edges across the fillet stand for its arcs. Without a range
        // the fit does not have to reach their inner points.
        for edge in &mut brep.edges {
            edge.carrier = EdgeCarrier::new(edge.curve().cloned(), None).unwrap();
        }
        let directrix = CurveId::mint(key("section")).unwrap();
        let section = [Point3::new(5.0, 0.0, -1.0), Point3::new(5.0, 9.0, -1.0)];
        brep.curves.push(Curve::new(
            directrix.clone(),
            CurveGeometry::Solved(chart(&section)),
        ));
        let wall = SurfaceId::mint(key("hidden-wall")).unwrap();
        let mut state = |name: &str, definition| {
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
            "sweep-construction",
            ProceduralSurfaceDefinition::LinearSweep(
                LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            ),
        );
        let offset = state(
            "offset-construction",
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                wall.clone(),
                cadmpeg_ir::scalar::FiniteReal::new(distance).unwrap(),
            )),
        );
        brep.surfaces[0].geometry = offset;
        brep.surfaces.push(Surface::new(wall, sweep));
        assert_eq!(
            unsolved(&mut brep, &StoredSpineCharts::new()),
            !on_the_floor,
            "{distance}"
        );
    }
}

fn ruled_floor(transpose: bool) -> SurfaceGeometry {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    let mut floor = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 4.5, 0.0),
                    Point3::new(1.0, 9.0, 0.0),
                ],
                vec![
                    Point3::new(9.0, 0.0, 0.0),
                    Point3::new(9.0, 4.5, 0.0),
                    Point3::new(9.0, 9.0, 0.0),
                ],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    if transpose {
        floor.transpose_parameter_axes();
    }
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(floor))
}

#[test]
fn a_ball_touches_a_wall_past_both_of_its_ends() {
    for transpose in [false, true] {
        let (mut brep, _) = corner_blend(chart(&[centre(0.0), centre(10.0)]));
        brep.surfaces[0].geometry = ruled_floor(transpose);
        let stored_support = brep.surfaces[0].geometry.clone();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let caches =
            complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new())
                .unwrap();
        assert!(
            !caches
                .issues
                .iter()
                .any(|issue| matches!(issue, BlendCacheIssue::Unsolved { .. })),
            "{:?}",
            caches.issues
        );
        assert_eq!(brep.surfaces[0].geometry, stored_support);
        let Some(SolvedSurfaceGeometry::Nurbs(cache)) = brep.surfaces[2].geometry.solved() else {
            panic!("the blend has a solved cache");
        };
        let blend = crate::xt::emitted::blend_surface::BlendCache {
            surface: cache.clone(),
            fit_tolerance: 1.0e-5,
        };
        let spine =
            crate::xt::emitted::blend_surface::ProjectedSpine::new(&brep.curves[0].geometry);
        let miss = crate::xt::emitted::blend_surface::vertex_miss(
            &ctx,
            &blend,
            &spine,
            &corners([0.0, 10.0], 1.0),
        )
        .unwrap()
        .unwrap();
        assert!(miss < 1.0e-5, "{miss}");
    }
}

#[test]
fn a_longer_wall_does_not_admit_a_wrong_blend_surface() {
    use crate::xt::emitted::project::site::BlendUnsolved;

    let (mut brep, _) = corner_blend(chart(&[centre(0.0), centre(10.0)]));
    brep.surfaces[0].geometry = ruled_floor(false);
    let mut wrong_vertex = brep.points[0].position().get();
    wrong_vertex.y += 1.0;
    brep.points[0].set_position(FinitePoint3::new(wrong_vertex).unwrap());
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let caches =
        complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new()).unwrap();
    assert!(matches!(
        brep.surfaces[2].geometry,
        SurfaceGeometry::Procedural { cache: None, .. }
    ));
    assert!(caches.issues.iter().any(|issue| matches!(
        issue,
        BlendCacheIssue::Unsolved {
            why: BlendUnsolved::Missed { miss, allowed }, ..
        } if *miss > *allowed && (*allowed - 0.25).abs() < 1.0e-12
    )));
}

#[test]
fn a_wall_that_cannot_go_on_keeps_the_construction_and_the_note() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    let (mut brep, _) = corner_blend(chart(&[centre(0.0), centre(10.0)]));
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(floor)) = ruled_floor(false) else {
        panic!("a NURBS floor");
    };
    let rational = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(floor.u_degree(), floor.u_knots().as_slice().to_vec(), false),
        NurbsSurfaceAxis::new(floor.v_degree(), floor.v_knots().as_slice().to_vec(), false),
        NurbsSurfaceLanes::new(
            floor.control_grid(),
            Some(vec![vec![1.0; 3], vec![2.0, 3.0, 4.0]]),
        ),
        false,
    )
    .unwrap();
    brep.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(rational));
    let construction = brep.surfaces[2].geometry.procedural_construction().cloned();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let caches =
        complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new()).unwrap();
    assert_eq!(
        brep.surfaces[2].geometry.procedural_construction(),
        construction.as_ref()
    );
    assert!(brep.surfaces[2].geometry.solved_cache().is_none());
    assert!(caches.issues.iter().any(|issue| matches!(
        issue,
        BlendCacheIssue::Unsolved { face, .. } if *face == brep.faces[0].id
    )));
}

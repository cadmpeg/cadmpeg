// SPDX-License-Identifier: Apache-2.0
//! Cylinder seam endpoint selection tests.

use cadmpeg_ir::math::{Point3, Vector3};

use super::{
    apply_seam_rewrites, apply_seam_steps, place_ring_seams, ring_seam_points, SeamRings, SeamStep,
};
use crate::xt::emitted::project::{ContextEdgeAdmission, ProjectedBrep, ProjectedSink};

const AXIS: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const REFERENCE: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

fn circles() -> [(Point3, f64); 2] {
    [
        (Point3::new(0.0, 0.0, 0.0), 2.0),
        (Point3::new(0.0, 0.0, 5.0), 2.0),
    ]
}

#[test]
fn free_ring_vertices_take_the_seam_opposite_the_reference() {
    assert_eq!(
        ring_seam_points(circles(), [None, None], AXIS, REFERENCE),
        Some([Point3::new(-2.0, 0.0, 0.0), Point3::new(-2.0, 0.0, 5.0)])
    );
}

#[test]
fn a_shared_ring_vertex_keeps_its_position_and_places_the_seam() {
    let shared = Point3::new(0.0, 2.0, 5.0);
    let [start, end] = ring_seam_points(circles(), [None, Some(shared)], AXIS, REFERENCE).unwrap();
    assert_eq!(end, shared);
    assert!(start.distance(Point3::new(0.0, 2.0, 0.0)) < 1e-12);
}

#[test]
fn two_shared_ring_vertices_off_one_axial_line_admit_no_seam() {
    assert_eq!(
        ring_seam_points(
            circles(),
            [
                Some(Point3::new(0.0, 2.0, 0.0)),
                Some(Point3::new(2.0, 0.0, 5.0))
            ],
            AXIS,
            REFERENCE,
        ),
        None
    );
    let aligned = [
        Some(Point3::new(0.0, -2.0, 0.0)),
        Some(Point3::new(0.0, -2.0, 5.0)),
    ];
    assert_eq!(
        ring_seam_points(circles(), aligned, AXIS, REFERENCE),
        Some([Point3::new(0.0, -2.0, 0.0), Point3::new(0.0, -2.0, 5.0)])
    );
}

fn ring_face(vertices: [u8; 2], z: f64, reference: Vector3) -> SeamRings<u8> {
    SeamRings {
        vertices,
        circles: [
            (Point3::new(0.0, 0.0, z), 2.0),
            (Point3::new(0.0, 0.0, z + 5.0), 2.0),
        ],
        stored: [None, None],
        axis: AXIS,
        reference,
    }
}

#[test]
fn faces_that_share_a_ring_vertex_take_one_seam_line() {
    let y = Vector3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    let minus_x = Vector3 {
        x: -1.0,
        y: 0.0,
        z: 0.0,
    };
    let faces = [
        ring_face([1, 2], 5.0, y),
        ring_face([0, 1], 0.0, REFERENCE),
        ring_face([2, 3], 10.0, minus_x),
    ];
    let seams = place_ring_seams(&faces);
    let line = |z: f64| Point3::new(0.0, -2.0, z);
    for (seam, z) in seams.iter().zip([5.0, 0.0, 10.0]) {
        let [start, end] = seam.unwrap();
        assert!(start.distance(line(z)) < 1e-12, "{start:?}");
        assert!(end.distance(line(z + 5.0)) < 1e-12, "{end:?}");
    }
}

#[test]
fn a_stored_ring_vertex_places_the_seams_of_the_faces_that_share_it() {
    let stored = Point3::new(2.0, 0.0, 10.0);
    let mut last = ring_face([2, 3], 5.0, REFERENCE);
    last.stored = [None, Some(stored)];
    let faces = [ring_face([1, 2], 0.0, REFERENCE), last];
    let seams = place_ring_seams(&faces);
    let [start, end] = seams[0].unwrap();
    assert!(
        start.distance(Point3::new(2.0, 0.0, 0.0)) < 1e-12,
        "{start:?}"
    );
    assert!(end.distance(Point3::new(2.0, 0.0, 5.0)) < 1e-12, "{end:?}");
    assert_eq!(seams[1].unwrap()[1], stored);
}

#[test]
fn zero_height_band_seam_emits_no_point_moves() {
    use crate::xt::emitted::project::{BrepArenas, ProjectedBrep};
    use crate::xt::identity::{
        ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles, XtScopeRole,
    };
    use crate::xt::policy::ParasolidProjectionPolicy;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
        Sense, Vertex,
    };

    const PROFILE: ParasolidIdentityProfile<'static> = ParasolidIdentityProfile::new("test");
    let mut brep = ProjectedBrep::default();
    let surface_id = SurfaceId::mint("test:seam:surface#0").unwrap();
    brep.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), AXIS, REFERENCE, 2.0).unwrap(),
        )),
    ));
    let face_id = FaceId::mint("test:seam:face#0").unwrap();
    let shell_id = ShellId::mint("test:seam:shell#0").unwrap();
    let loop_ids = [
        LoopId::mint("test:seam:loop#0").unwrap(),
        LoopId::mint("test:seam:loop#1").unwrap(),
    ];
    brep.faces.push(Face::new(
        face_id.clone(),
        shell_id,
        surface_id,
        Sense::Forward,
        FaceLoops::unspecified(loop_ids.to_vec()),
    ));
    for (slot, (loop_id, normal)) in loop_ids
        .iter()
        .zip([AXIS, Vector3::new(0.0, 0.0, -1.0)])
        .enumerate()
    {
        let curve_id = CurveId::mint(format!("test:seam:curve#{slot}")).unwrap();
        let edge_id = EdgeId::mint(format!("test:seam:edge#{slot}")).unwrap();
        let coedge_id = CoedgeId::mint(format!("test:seam:coedge#{slot}")).unwrap();
        let vertex_id = VertexId::mint(format!("test:seam:vertex#{slot}")).unwrap();
        let point_id = PointId::mint(format!("test:seam:point#{slot}")).unwrap();
        brep.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(Point3::new(0.0, 0.0, 0.0), normal, REFERENCE, 2.0).unwrap(),
            )),
        ));
        brep.points.push(Point::new(
            point_id.clone(),
            FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap(),
            None,
        ));
        brep.vertices.push(Vertex::new(vertex_id.clone(), point_id));
        brep.edges.push(Edge {
            ends: Some(EdgeEnds::new(vertex_id.clone(), vertex_id)),
            ..Edge::new(edge_id.clone(), EdgeCarrier::unbounded(Some(curve_id)))
        });
        brep.coedges.push(Coedge::new(
            coedge_id.clone(),
            loop_id.clone(),
            edge_id,
            coedge_id.clone(),
            Sense::Forward,
        ));
        brep.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge_id], Vec::new()).unwrap()),
        });
    }
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let host =
        ParasolidProjectionPolicy::new(XtProfiles::new(&PROFILE, &ParasolidAnnotationProfile));
    let seams = super::synthesize_band_seams(
        &ctx,
        BrepArenas::of(&brep),
        super::BandSeamInputs {
            policy: &host,
            scope_role: XtScopeRole::Stream(0),
            key_prefix: "band-seam:",
            loop_operation: "test",
        },
    )
    .unwrap();
    assert!(
        !seams
            .steps
            .iter()
            .any(|step| matches!(step, super::SeamStep::Point { .. })),
        "skipped zero-height band seam must not move vertices: {:?}",
        seams.steps
    );
}

#[test]
fn a_moved_ring_vertex_states_a_derived_position_and_a_seam_record_no_source() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::Exactness;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let [moved, kept, built] = ["xt:brep:point#1", "xt:brep:point#2", "xt:brep:point#3"]
        .map(|id| cadmpeg_ir::ids::PointId::try_from(id).unwrap());
    let stored = FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap();
    let seam = FinitePoint3::new(Point3::new(-2.0, 0.0, 0.0)).unwrap();
    let mut brep = ProjectedBrep::default();
    for id in [&moved, &kept] {
        brep.points
            .push(cadmpeg_ir::topology::Point::new(id.clone(), stored, None));
    }
    let mut annotations = AnnotationBuilder::new();
    let rewrites = apply_seam_steps(
        &mut ProjectedSink {
            brep: &mut brep,
            annotations: &mut annotations,
            solves: None,
        },
        &mut ContextEdgeAdmission(&ctx, "admit a seam record"),
        vec![
            SeamStep::Point {
                id: moved.clone(),
                position: seam,
            },
            SeamStep::Built((&built).into()),
        ],
    )
    .unwrap();
    apply_seam_rewrites(&mut brep, rewrites).unwrap();

    assert_eq!(brep.points[0].position(), seam);
    assert_eq!(brep.points[1].position(), stored);
    let annotations = annotations.build();
    let fields: Vec<_> = annotations.exactness()[moved.as_str()]
        .fields()
        .iter()
        .map(|(field, exactness)| (field.as_str(), *exactness))
        .collect();
    assert_eq!(fields, [("position", Exactness::Derived)]);
    assert!(!annotations.exactness().contains_key(kept.as_str()));
    let note = &annotations.exactness()[built.as_str()];
    assert_eq!(note.entity(), Exactness::Derived);
    assert!(annotations.provenance.is_empty());
}

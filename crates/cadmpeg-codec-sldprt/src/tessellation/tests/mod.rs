// SPDX-License-Identifier: Apache-2.0
use cadmpeg_test_support::EditableDecodeResult;

use super::agree_surface_tokens;
use super::analytic_surface_residual;
use super::assign_face_key_owners;
use super::assign_persistent_owners;
use super::circle_overlaps_polygon;
use super::circular_interval;
use super::circular_interval_contains;
use super::display_face_key;
use super::persistent_surface_references;
use super::planar_boundary_samples;
use super::plane_frame;
use super::shortest_arc_span;
use super::ByteRange;
use super::CircularHole;
use super::DisplayFace;
use super::FaceKeyBinding;
use super::Mesh;
use super::PersistentFaceBinding;
use super::PersistentSurfaceReference;
use super::PlanarHole;
use super::PlanarOuter;
use super::PlanarTrim;
use super::PlaneFrame;
use super::TrimPolygon;
use super::EPS_DISPLAY_QUANTIZATION;
use crate::brep::feature_source::FeatureSourceId;
use crate::brep::PersistentFaceIdentity;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Sense;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossTaxonomy;

use crate::SldprtCodec;

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::face_key_attribute;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_nodes;
use crate::test_support::tessellation::descriptor;
use crate::test_support::tessellation::display_list_payload;
use crate::test_support::tessellation::display_list_payload_with_positions;
use crate::test_support::tessellation::extended_display_list_payload;
use crate::test_support::tessellation::face_key_metadata;
use crate::test_support::tessellation::face_key_metadata_with_state;
use crate::test_support::tessellation::sldprt_with_body_and_display_list;
use crate::test_support::tessellation::sldprt_with_body_and_display_payload;
use cadmpeg_ir::geometry::{nurbs::NurbsSurface, Curve, Surface};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

const EPS_CONTAINS: f64 = 1.0e-9;

mod display_references;
mod display_tables;
mod extended_forms;
mod nurbs_display;

macro_rules! assign_unique_surface_owners {
    ($model:expr) => {{
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("test context");
        crate::tessellation::assign_unique_surface_owners(
            &ctx,
            $model,
            &std::collections::HashSet::default(),
            &mut Vec::new(),
        )
        .map(|owned| {
            owned
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect::<Vec<_>>()
        })
    }};
}

macro_rules! planar_contains_mesh {
    ($trim:expr, $mesh:expr, $tolerance:expr) => {{
        $trim.contains_mesh(
            &crate::tessellation::MeshSamples::of($mesh),
            cadmpeg_ir::transform::Transform::identity(),
            $tolerance,
            &cadmpeg_core::decode::WorkBudget::new(usize::MAX),
        )
    }};
}

fn decoded_references(payload: &[u8], range: ByteRange) -> Vec<PersistentSurfaceReference> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("root");
    persistent_surface_references(&ctx, payload, range)
        .expect("compute the persistent surface references")
}

fn table() -> Vec<u8> {
    let mut out = descriptor(4, 8, 1, &3_u32.to_le_bytes());
    let positions = [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    out.extend(descriptor(12, 100, 3, &positions));
    out.extend(descriptor(12, 100, 3, &[0; 36]));
    out.extend(descriptor(4, 8, 4, &[0; 16]));
    out.extend(descriptor(4, 8, 1, &4_u32.to_le_bytes()));
    out.extend(descriptor(1, 8, 4, &[0; 4]));
    out
}

#[test]
fn analytic_surface_residuals_measure_normal_distance() {
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 2.0).unit().unwrap(),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 2.0).unit().unwrap(),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        )
        .unwrap(),
    ));
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .unwrap(),
    ));
    let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
            2.0,
        )
        .unwrap(),
    ));
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            0.5,
            std::f64::consts::FRAC_PI_4,
        )
        .unwrap(),
    ));

    for (surface, point, displaced) in [
        (
            &plane,
            Point3::new(3.0, 4.0, 2.0),
            Point3::new(3.0, 4.0, 2.5),
        ),
        (
            &cylinder,
            Point3::new(3.0, 0.0, 7.0),
            Point3::new(3.5, 0.0, 7.0),
        ),
        (
            &sphere,
            Point3::new(5.0, 2.0, 3.0),
            Point3::new(5.5, 2.0, 3.0),
        ),
        (
            &torus,
            Point3::new(7.0, 0.0, 0.0),
            Point3::new(7.5, 0.0, 0.0),
        ),
    ] {
        assert_eq!(
            analytic_surface_residual(surface.solved().expect("solved carrier"), point),
            Some(0.0)
        );
        assert!(
            analytic_surface_residual(surface.solved().expect("solved carrier"), displaced)
                .is_some_and(|residual| residual > 0.0)
        );
    }

    let local_radius = 3.0 + 2.0 * std::f64::consts::FRAC_PI_4.tan();
    let cone_point = Point3::new(local_radius, 0.0, 2.0);
    assert!(
        analytic_surface_residual(cone.solved().expect("solved carrier"), cone_point)
            .is_some_and(|residual| residual <= f64::EPSILON * 128.0)
    );
    assert!(analytic_surface_residual(
        cone.solved().expect("solved carrier"),
        Point3::new(local_radius + 0.5, 0.0, 2.0)
    )
    .is_some_and(|residual| residual > 0.0));
}

fn add_face(ir: &mut CadIr, name: &str, geometry: SurfaceGeometry, corners: [Point3; 4]) -> FaceId {
    let face_id =
        FaceId::mint(format!("synthetic:test:face#face-{name}")).expect("identity grammar");
    let loop_id =
        LoopId::mint(format!("synthetic:test:loop#loop-{name}")).expect("identity grammar");
    let surface_id = SurfaceId::mint(format!("synthetic:test:surface#surface-{name}"))
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry,
        source_object: None,
    });

    let coedge_ids = (0..4)
        .map(|index| {
            CoedgeId::mint(format!("synthetic:test:coedge#coedge-{name}-{index}"))
                .expect("identity grammar")
        })
        .collect::<Vec<_>>();
    for (index, corner) in corners.iter().copied().enumerate() {
        let point_id = PointId::mint(format!("synthetic:test:point#point-{name}-{index}"))
            .expect("identity grammar");
        let vertex_id = VertexId::mint(format!("synthetic:test:vertex#vertex-{name}-{index}"))
            .expect("identity grammar");
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            cadmpeg_ir::units::FinitePoint3::new(corner).expect("a finite position is a point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex_id,
            point: point_id,
            tolerance: None,
        });
    }
    for (index, origin) in corners.iter().copied().enumerate() {
        let next = (index + 1) % 4;
        let curve_id = CurveId::mint(format!("synthetic:test:curve#curve-{name}-{index}"))
            .expect("identity grammar");
        let edge_id = EdgeId::mint(format!("synthetic:test:edge#edge-{name}-{index}"))
            .expect("identity grammar");
        let direction = corners[next].vector_from(origin).unit().unwrap();
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(origin, direction).unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id)),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint(format!("synthetic:test:vertex#vertex-{name}-{index}"))
                    .expect("identity grammar"),
                VertexId::mint(format!("synthetic:test:vertex#vertex-{name}-{next}"))
                    .expect("identity grammar"),
            )),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: coedge_ids[index].clone(),
            owner_loop: loop_id.clone(),
            edge: edge_id,
            radial_next: coedge_ids[index].clone(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(coedge_ids, Vec::new()).expect("valid loop ring"),
        ),
    });
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: face_id.clone(),
        shell: ShellId::mint("synthetic:test:shell#shell").expect("identity grammar"),
        surface: surface_id,
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id]),
        name: None,
        color: None,
        tolerance: None,
    });
    face_id
}

fn add_square_face(ir: &mut CadIr, name: &str, x: f64) -> FaceId {
    add_face(
        ir,
        name,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        [
            Point3::new(x, -1.0, 0.0),
            Point3::new(x + 2.0, -1.0, 0.0),
            Point3::new(x + 2.0, 1.0, 0.0),
            Point3::new(x, 1.0, 0.0),
        ],
    )
}

#[test]
fn face_tolerance_below_display_resolution_is_refused() {
    let mut ir = CadIr::empty();
    let face_id = add_square_face(&mut ir, "below-display-floor", 0.0);
    let stated = EPS_DISPLAY_QUANTIZATION / 2.0;
    ir.geometry
        .faces
        .iter_mut()
        .find(|face| face.id == face_id)
        .expect("test face exists")
        .tolerance = Some(
        cadmpeg_ir::scalar::PositiveLength::new(stated)
            .expect("the test tolerance is positive and finite"),
    );

    let error = assign_unique_surface_owners!(&mut ir)
        .expect_err("a display lane cannot evaluate a finer stated tolerance");
    let text = error.to_string();
    assert!(text.contains(face_id.as_str()), "{text}");
    assert!(text.contains(&stated.to_string()), "{text}");
    assert!(
        text.contains(&EPS_DISPLAY_QUANTIZATION.to_string()),
        "{text}"
    );
}

fn test_nurbs_surface() -> NurbsSurface {
    let heights = [0.0, 0.25, 0.0, 0.25, 0.9, 0.25, 0.0, 0.25, 0.0];
    let control_points = (0..3)
        .map(|u| {
            (0..3)
                .map(|v| {
                    Point3::new(
                        cadmpeg_core::convert::f64_from_index(u).expect("grid index is exact"),
                        cadmpeg_core::convert::f64_from_index(v).expect("grid index is exact"),
                        heights[u * 3 + v],
                    )
                })
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            false,
        ),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            false,
        ),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(control_points, None),
        false,
    )
    .expect("valid test NURBS surface")
}

fn flat_test_nurbs_surface() -> NurbsSurface {
    let mut surface = test_nurbs_surface();
    surface
        .try_map_control_points(|_, point| {
            let mut point = point.get();
            point.z = 0.0;
            cadmpeg_ir::units::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .unwrap();
    surface
}

fn test_nurbs_corners(surface: &NurbsSurface) -> [Point3; 4] {
    [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| {
        cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            u,
            v,
        )
        .unwrap()
        .get()
    })
}

fn test_nurbs_point_normal(surface: &NurbsSurface, u: f64, v: f64) -> (Point3, Vector3) {
    let partials = cadmpeg_ir::eval::nurbs_surface_partials(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        u,
        v,
    )
    .unwrap();
    (
        partials.point.get(),
        partials.du.cross(partials.dv.get()).unit().unwrap(),
    )
}

fn add_cylindrical_patch_face(ir: &mut CadIr, name: &str, min_z: f64, max_z: f64) -> FaceId {
    let radius = 5.0;
    let angles = [0.0, std::f64::consts::FRAC_PI_2];
    let point_at = |angle: f64, z: f64| Point3::new(radius * angle.cos(), radius * angle.sin(), z);
    let corners = [
        point_at(angles[0], min_z),
        point_at(angles[1], min_z),
        point_at(angles[1], max_z),
        point_at(angles[0], max_z),
    ];
    let face_id =
        FaceId::mint(format!("synthetic:test:face#face-{name}")).expect("identity grammar");
    let loop_id =
        LoopId::mint(format!("synthetic:test:loop#loop-{name}")).expect("identity grammar");
    let surface_id = SurfaceId::mint(format!("synthetic:test:surface#surface-{name}"))
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
        source_object: None,
    });

    let vertex_ids = corners
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let point_id = PointId::mint(format!("synthetic:test:point#point-{name}-{index}"))
                .expect("identity grammar");
            let vertex_id = VertexId::mint(format!("synthetic:test:vertex#vertex-{name}-{index}"))
                .expect("identity grammar");
            ir.geometry.points.push(Point::new(
                point_id.clone(),
                cadmpeg_ir::units::FinitePoint3::new(*point).expect("a finite position is a point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: vertex_id.clone(),
                point: point_id,
                tolerance: None,
            });
            vertex_id
        })
        .collect::<Vec<_>>();
    let coedge_ids = (0..4)
        .map(|index| {
            CoedgeId::mint(format!("synthetic:test:coedge#coedge-{name}-{index}"))
                .expect("identity grammar")
        })
        .collect::<Vec<_>>();
    let curve_geometries = [
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, min_z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                corners[1],
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, max_z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                corners[3],
                Vector3::new(0.0, 0.0, -1.0),
            )
            .unwrap(),
        )),
    ];
    for (index, geometry) in curve_geometries.into_iter().enumerate() {
        let next = (index + 1) % 4;
        let curve_id = CurveId::mint(format!("synthetic:test:curve#curve-{name}-{index}"))
            .expect("identity grammar");
        let edge_id = EdgeId::mint(format!("synthetic:test:edge#edge-{name}-{index}"))
            .expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id)),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_ids[index].clone(),
                vertex_ids[next].clone(),
            )),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: coedge_ids[index].clone(),
            owner_loop: loop_id.clone(),
            edge: edge_id,
            radial_next: coedge_ids[index].clone(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(coedge_ids, Vec::new()).expect("valid loop ring"),
        ),
    });
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: face_id.clone(),
        shell: ShellId::mint("synthetic:test:shell#shell").expect("identity grammar"),
        surface: surface_id,
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id]),
        name: None,
        color: None,
        tolerance: None,
    });
    face_id
}

fn model_with_body() -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![Body {
        id: BodyId::mint("synthetic:test:body#body").expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    }];
    ir.geometry.regions = vec![Region::new(
        RegionId::mint("synthetic:test:region#region").expect("identity grammar"),
        BodyId::mint("synthetic:test:body#body").expect("identity grammar"),
        vec![ShellId::mint("synthetic:test:shell#shell").expect("identity grammar")],
    )];

    ir
}

fn set_shell_faces(ir: &mut CadIr, faces: &[FaceId]) {
    let shell = ir.geometry.regions[0]
        .stated_shells()
        .cloned()
        .collect::<Vec<_>>()[0]
        .clone();
    ir.geometry.shells = vec![Shell::new(shell.clone(), ir.geometry.regions[0].id.clone())];
    for face in &mut ir.geometry.faces {
        if faces.contains(&face.id) {
            face.shell = shell.clone();
        }
    }
}

fn persistent_mesh(id: &str) -> Tessellation {
    mesh_from(
        id,
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        vec![[0, 1, 2]],
    )
}

fn mesh_from(
    id: impl Into<String>,
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
) -> Tessellation {
    Tessellation::new(
        cadmpeg_ir::tessellation::TessellationId::mint(id.into()).expect("valid identity"),
        cadmpeg_ir::tessellation::TessellationMesh::List {
            vertices,
            triangles,
        },
        Vec::new(),
    )
    .expect("valid tessellation")
}

fn persistent_identity(source: u32, local: u32, trailing_fields: &[u32]) -> PersistentFaceIdentity {
    PersistentFaceIdentity {
        feature_source_id: source.try_into().unwrap(),
        local_id: local,
        trailing_fields: trailing_fields.to_vec(),
    }
}

fn framed_surface_reference(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut payload = vec![0xff, 0xfe, 0xff, units.len().try_into().unwrap()];
    payload.extend(units.into_iter().flat_map(u16::to_le_bytes));
    payload
}

#[test]
fn persistent_surface_identity_requires_agreeing_duplicates() {
    let face = DisplayFace {
        mesh: Mesh::default(),
        table: ByteRange::new(0, 1).expect("ordered range"),
        metadata: ByteRange::new(1, 2).expect("ordered range"),
        surface_references: vec![
            PersistentSurfaceReference::Complete(persistent_identity(7, 3, &[])),
            PersistentSurfaceReference::Complete(persistent_identity(7, 3, &[])),
        ],
    };
    assert_eq!(
        face.feature_source_id().map(FeatureSourceId::value),
        Some(7)
    );
    let expected = persistent_identity(7, 3, &[]);
    assert_eq!(
        agree_surface_tokens(&face.surface_references).identity(),
        Some(expected)
    );

    let mut conflicting = face;
    if let PersistentSurfaceReference::Complete(identity) = &mut conflicting.surface_references[1] {
        identity.local_id = 4;
    }
    assert_eq!(
        conflicting.feature_source_id().map(FeatureSourceId::value),
        Some(7)
    );
    assert_eq!(
        agree_surface_tokens(&conflicting.surface_references).identity(),
        None
    );
}

#[test]
fn persistent_surface_identity_binds_one_face_and_body() {
    let mut ir = model_with_body();
    let face = add_square_face(&mut ir, "persistent", 0.0);
    set_shell_faces(&mut ir, std::slice::from_ref(&face));
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));

    let face_identities = vec![(face.clone(), persistent_identity(7, 3, &[]))];
    let bindings = vec![PersistentFaceBinding {
        tessellation: "synthetic:test:tessellation#mesh".into(),
        identity: persistent_identity(7, 3, &[]),
    }];

    assert_eq!(
        assign_persistent_owners(
            &mut ir,
            &face_identities,
            &bindings,
            &std::collections::HashSet::default()
        ),
        vec![
            cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#mesh")
                .unwrap()
        ]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![face]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );
}

#[test]
fn persistent_surface_identity_rejects_ambiguous_face_or_mesh_keys() {
    let mut ir = model_with_body();
    let first = add_square_face(&mut ir, "first-persistent", 0.0);
    let second = add_square_face(&mut ir, "second-persistent", 3.0);
    set_shell_faces(&mut ir, &[first.clone(), second.clone()]);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_identities = vec![
        (first.clone(), persistent_identity(7, 3, &[])),
        (second.clone(), persistent_identity(7, 3, &[])),
    ];
    let binding = PersistentFaceBinding {
        tessellation: "synthetic:test:tessellation#mesh".into(),
        identity: persistent_identity(7, 3, &[]),
    };
    assert!(assign_persistent_owners(
        &mut ir,
        &face_identities,
        &[binding],
        &std::collections::HashSet::default()
    )
    .is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());

    let mut ir = model_with_body();
    let first = add_square_face(&mut ir, "first-mesh", 0.0);
    let second = add_square_face(&mut ir, "second-mesh", 3.0);
    set_shell_faces(&mut ir, &[first.clone(), second.clone()]);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_identities = vec![
        (first.clone(), persistent_identity(7, 3, &[])),
        (second.clone(), persistent_identity(8, 4, &[])),
    ];
    let bindings = vec![
        PersistentFaceBinding {
            tessellation: "synthetic:test:tessellation#mesh".into(),
            identity: persistent_identity(7, 3, &[]),
        },
        PersistentFaceBinding {
            tessellation: "synthetic:test:tessellation#mesh".into(),
            identity: persistent_identity(8, 4, &[]),
        },
    ];
    assert!(assign_persistent_owners(
        &mut ir,
        &face_identities,
        &bindings,
        &std::collections::HashSet::default()
    )
    .is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());
}

#[test]
fn persistent_surface_identity_preserves_empty_zero_length_and_tail_order() {
    let mut ir = model_with_body();
    let tails: [&[u32]; 5] = [&[], &[0], &[10], &[10, 8], &[8, 10]];
    let mut identities = Vec::new();
    let mut bindings = Vec::new();
    let mut faces = Vec::new();
    for (index, tail) in tails.into_iter().enumerate() {
        let face = add_square_face(
            &mut ir,
            &format!("tail-{index}"),
            f64::from(u32::try_from(index).unwrap()) * 3.0,
        );
        let mesh = format!("synthetic:test:tessellation#tail-{index}");
        ir.model.tessellations.push(persistent_mesh(&mesh));
        let identity = persistent_identity(7, 11, tail);
        identities.push((face.clone(), identity.clone()));
        bindings.push(PersistentFaceBinding {
            tessellation: mesh,
            identity,
        });
        faces.push(face);
    }
    set_shell_faces(&mut ir, &faces);
    assert_eq!(
        assign_persistent_owners(
            &mut ir,
            &identities,
            &bindings,
            &std::collections::HashSet::default()
        )
        .len(),
        5
    );
    for (mesh, expected) in ir.model.tessellations.iter().zip(&faces) {
        assert_eq!(mesh.of.faces(), std::slice::from_ref(expected));
    }
}

#[test]
fn persistent_surface_identity_distinguishes_trailing_path_fields() {
    let mut ir = model_with_body();
    let first = add_square_face(&mut ir, "first-tail", 0.0);
    let second = add_square_face(&mut ir, "second-tail", 3.0);
    set_shell_faces(&mut ir, &[first.clone(), second.clone()]);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_identities = vec![
        (first.clone(), persistent_identity(266, 2, &[0])),
        (second.clone(), persistent_identity(266, 2, &[1])),
    ];
    let binding = PersistentFaceBinding {
        tessellation: "synthetic:test:tessellation#mesh".into(),
        identity: persistent_identity(266, 2, &[1]),
    };

    assert_eq!(
        assign_persistent_owners(
            &mut ir,
            &face_identities,
            &[binding],
            &std::collections::HashSet::default()
        ),
        vec![
            cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#mesh")
                .unwrap()
        ]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![second]);
}

fn key_binding(mesh: &str, key: u32) -> FaceKeyBinding {
    FaceKeyBinding {
        tessellation: mesh.into(),
        key,
    }
}

#[test]
fn face_key_binds_one_table_to_one_face_and_body() {
    let mut ir = model_with_body();
    let first = add_square_face(&mut ir, "first-key", 0.0);
    let second = add_square_face(&mut ir, "second-key", 0.0);
    set_shell_faces(&mut ir, &[first.clone(), second.clone()]);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_keys = vec![(first, 0x4173_00a6), (second.clone(), 0x4173_00a7)];

    assert_eq!(
        assign_face_key_owners(
            &mut ir,
            &face_keys,
            &[key_binding("synthetic:test:tessellation#mesh", 0x4173_00a7)],
            &std::collections::HashSet::default(),
        ),
        vec![
            cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#mesh")
                .unwrap()
        ]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![second]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );
}

#[test]
fn repeated_face_key_on_two_faces_or_two_tables_binds_nothing() {
    let mut ir = model_with_body();
    let first = add_square_face(&mut ir, "first-repeat", 0.0);
    let second = add_square_face(&mut ir, "second-repeat", 3.0);
    set_shell_faces(&mut ir, &[first.clone(), second.clone()]);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_keys = vec![(first.clone(), 7), (second.clone(), 7)];
    assert!(assign_face_key_owners(
        &mut ir,
        &face_keys,
        &[key_binding("synthetic:test:tessellation#mesh", 7)],
        &std::collections::HashSet::default(),
    )
    .is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());

    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#other"));
    let face_keys = vec![(first, 7), (second, 8)];
    let bindings = [
        key_binding("synthetic:test:tessellation#mesh", 7),
        key_binding("synthetic:test:tessellation#other", 7),
    ];
    assert!(assign_face_key_owners(
        &mut ir,
        &face_keys,
        &bindings,
        &std::collections::HashSet::default()
    )
    .is_empty());
    assert!(ir
        .model
        .tessellations
        .iter()
        .all(|mesh| mesh.of.faces().is_empty()));
}

/// Put `active` on the body of [`model_with_body`] and `stored` on a second
/// body, which is returned: the body of a configuration that is not active.
fn split_between_two_bodies(ir: &mut CadIr, active: &FaceId, stored: &FaceId) -> BodyId {
    set_shell_faces(ir, std::slice::from_ref(active));
    let body = BodyId::mint("synthetic:test:body#stored").expect("identity grammar");
    let region = RegionId::mint("synthetic:test:region#stored").expect("identity grammar");
    let shell = ShellId::mint("synthetic:test:shell#stored").expect("identity grammar");
    let mut second = ir.geometry.bodies[0].clone();
    second.id = body.clone();
    ir.geometry.bodies.push(second);
    ir.geometry.regions.push(Region::new(
        region.clone(),
        body.clone(),
        vec![shell.clone()],
    ));
    ir.geometry.shells.push(Shell::new(shell.clone(), region));
    for face in &mut ir.geometry.faces {
        if face.id == *stored {
            face.shell = shell.clone();
        }
    }
    body
}

#[test]
fn a_face_key_repeated_on_a_stored_body_binds_the_active_face() {
    let mut ir = model_with_body();
    let active = add_square_face(&mut ir, "active-key", 0.0);
    let stored = add_square_face(&mut ir, "stored-key", 0.0);
    let stored_body = split_between_two_bodies(&mut ir, &active, &stored);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_keys = vec![(active.clone(), 7), (stored, 7)];

    assert_eq!(
        assign_face_key_owners(
            &mut ir,
            &face_keys,
            &[key_binding("synthetic:test:tessellation#mesh", 7)],
            &std::collections::HashSet::from([stored_body]),
        ),
        vec![
            cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#mesh")
                .unwrap()
        ]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![active]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );
}

#[test]
fn a_persistent_identity_repeated_on_a_stored_body_binds_the_active_face() {
    let mut ir = model_with_body();
    let active = add_square_face(&mut ir, "active-persistent", 0.0);
    let stored = add_square_face(&mut ir, "stored-persistent", 0.0);
    let stored_body = split_between_two_bodies(&mut ir, &active, &stored);
    ir.model
        .tessellations
        .push(persistent_mesh("synthetic:test:tessellation#mesh"));
    let face_identities = vec![
        (active.clone(), persistent_identity(7, 3, &[])),
        (stored, persistent_identity(7, 3, &[])),
    ];
    let binding = PersistentFaceBinding {
        tessellation: "synthetic:test:tessellation#mesh".into(),
        identity: persistent_identity(7, 3, &[]),
    };

    assert_eq!(
        assign_persistent_owners(
            &mut ir,
            &face_identities,
            &[binding],
            &std::collections::HashSet::from([stored_body]),
        ),
        vec![
            cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#mesh")
                .unwrap()
        ]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![active]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );
}

#[test]
fn display_face_key_reads_the_key_under_either_boolean_state_word_and_under_no_other() {
    let key_table = |state: u32, key: u32| {
        let mut payload = vec![0; 0x100];
        payload[0x60..0x64].copy_from_slice(&state.to_le_bytes());
        payload[0x64..0x68].copy_from_slice(&key.to_le_bytes());
        payload
    };
    let face = |start: usize, end: usize| DisplayFace {
        mesh: Mesh::default(),
        table: ByteRange::new(0, start).expect("ordered range"),
        metadata: ByteRange::new(start, end).expect("ordered range"),
        surface_references: Vec::new(),
    };
    let alone = [face(0, 0x100)];
    assert_eq!(
        display_face_key(&key_table(1, 0x4173_00a6), &alone, 0),
        Some(0x4173_00a6)
    );
    assert_eq!(
        display_face_key(&key_table(0, 0x4173_00a6), &alone, 0),
        Some(0x4173_00a6)
    );
    assert_eq!(display_face_key(&key_table(1, 0), &alone, 0), None);
    assert_eq!(display_face_key(&key_table(0, 0), &alone, 0), None);
    // A word outside the Boolean cell states no supported metadata block, so
    // the interval carries no key (spec §8).
    assert_eq!(
        display_face_key(&key_table(2, 0x4173_00a6), &alone, 0),
        None
    );

    let next = DisplayFace {
        table: ByteRange::new(0x66, 0x80).expect("ordered range"),
        ..face(0x80, 0x100)
    };
    assert_eq!(
        display_face_key(&key_table(1, 0x4173_00a6), &[face(0, 0x100), next], 0),
        None
    );
}

#[test]
fn a_table_whose_state_word_is_0_binds_its_face_through_the_key() {
    let key = 0x4173_00a6;
    let lifted = [0.0, 0.0, 0.5, 1.0, 0.0, 0.5, 0.0, 1.0, 0.5];
    let mut keyed_display = display_list_payload_with_positions(lifted);
    keyed_display.extend(face_key_metadata_with_state(0, key));
    let mut nodes = triangle_nodes();
    face_key_attribute(&mut nodes, 10, key);
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body_and_display_payload(
                    &nodes.stream_body(),
                    &keyed_display,
                )),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let face = decoded.ir().geometry.faces[0].id.clone();
    assert!(face.as_str().ends_with("face#10"));
    assert_eq!(decoded.ir().model.tessellations[0].of.faces(), vec![face]);
    assert!(decoded.ir().model.tessellations[0].of.body().is_some());
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "tessellation.face-ownership-unresolved"));
}

#[test]
fn face_key_attribute_binds_a_display_table_off_its_face_support() {
    let key = 0x4173_00a6;
    let lifted = [0.0, 0.0, 0.5, 1.0, 0.0, 0.5, 0.0, 1.0, 0.5];
    let mut keyed_display = display_list_payload_with_positions(lifted);
    keyed_display.extend(face_key_metadata(key));
    let decode = |body: &[u8], display: &[u8]| {
        EditableDecodeResult::from(
            SldprtCodec
                .decode(
                    &mut Cursor::new(sldprt_with_body_and_display_payload(body, display)),
                    &DecodeOptions::default(),
                )
                .unwrap(),
        )
    };

    let unkeyed = decode(&triangle_body(), &keyed_display);
    assert!(unkeyed.ir().model.tessellations[0].of.faces().is_empty());

    let mut nodes = triangle_nodes();
    face_key_attribute(&mut nodes, 10, key);
    let keyed = decode(&nodes.stream_body(), &keyed_display);
    let face = keyed.ir().geometry.faces[0].id.clone();
    assert!(face.as_str().ends_with("face#10"));
    assert_eq!(keyed.ir().model.tessellations[0].of.faces(), vec![face]);
    assert!(keyed.ir().model.tessellations[0].of.body().is_some());
}

#[test]
fn bounded_planar_trim_selects_between_coincident_supports() {
    let mut ir = model_with_body();
    let first = add_square_face(&mut ir, "first", -4.0);
    let second = add_square_face(&mut ir, "second", 2.0);
    set_shell_faces(&mut ir, &[first.clone(), second.clone()]);
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#mesh")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: vec![
                    Point3::new(2.25, -0.75, 0.0),
                    Point3::new(3.75, -0.75, 0.0),
                    Point3::new(3.0, 0.75, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![second]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );

    ir.geometry
        .faces
        .iter_mut()
        .find(|face| face.id == first)
        .unwrap()
        .loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
    ir.model.tessellations[0].of = cadmpeg_ir::tessellation::Meshed::Unresolved;
    assert!(assign_unique_surface_owners!(&mut ir).unwrap().is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());
}

#[test]
fn bounded_cylindrical_trim_selects_between_coincident_supports() {
    let mut ir = model_with_body();
    let lower = add_cylindrical_patch_face(&mut ir, "lower", 0.0, 1.0);
    let upper = add_cylindrical_patch_face(&mut ir, "upper", 2.0, 3.0);
    set_shell_faces(&mut ir, &[lower.clone(), upper.clone()]);
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#lower-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: vec![
                    Point3::new(5.0, 0.0, 0.25),
                    Point3::new(0.0, 5.0, 0.25),
                    Point3::new(5.0, 0.0, 0.75),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#lower-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![lower]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );
}

#[test]
fn chordal_cylindrical_mesh_records_measured_support_deflection() {
    let mut ir = model_with_body();
    let face = add_cylindrical_patch_face(&mut ir, "chordal", 0.0, 1.0);
    set_shell_faces(&mut ir, std::slice::from_ref(&face));
    let deflection = 0.1;
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#chordal-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vec![
                    Point3::new(5.0 - deflection, 0.0, 0.25),
                    Point3::new(0.0, 5.0 - deflection, 0.25),
                    Point3::new(5.0 - deflection, 0.0, 0.75),
                ],
                vec![[0, 1, 2]],
                Some(vec![
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                ]),
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#chordal-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![face]);
    assert!(ir.model.tessellations[0]
        .chordal_deflection()
        .is_some_and(|value| (value.get() - deflection).abs() <= f64::EPSILON * 128.0));
}

#[test]
fn chordal_cylindrical_mesh_uses_unique_trim_when_normals_disagree() {
    let mut ir = model_with_body();
    let face = add_cylindrical_patch_face(&mut ir, "inconsistent-normals", 0.0, 1.0);
    set_shell_faces(&mut ir, std::slice::from_ref(&face));
    let deflection = 0.1;
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#inconsistent-normals-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vec![
                    Point3::new(5.0 - deflection, 0.0, 0.25),
                    Point3::new(0.0, 5.0 - deflection, 0.25),
                    Point3::new(5.0 - deflection, 0.0, 0.75),
                ],
                vec![[0, 1, 2]],
                Some(vec![
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 0.0, 1.0),
                ]),
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#inconsistent-normals-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![face]);
    assert!(ir.model.tessellations[0]
        .chordal_deflection()
        .is_some_and(|value| (value.get() - deflection).abs() <= f64::EPSILON * 128.0));
}

#[test]
fn off_surface_planar_mesh_does_not_become_a_chordal_cache() {
    let mut ir = model_with_body();
    let face = add_square_face(&mut ir, "off-surface", 0.0);
    set_shell_faces(&mut ir, &[face]);
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#off-surface-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vec![
                    Point3::new(0.25, -0.75, 0.1),
                    Point3::new(1.75, -0.75, 0.1),
                    Point3::new(1.0, 0.75, 0.1),
                ],
                vec![[0, 1, 2]],
                Some(vec![
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 0.0, 1.0),
                ]),
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert!(assign_unique_surface_owners!(&mut ir).unwrap().is_empty());
    assert!(ir.model.tessellations[0].of.body().is_none());
    assert!(ir.model.tessellations[0].of.faces().is_empty());
}

#[test]
fn cylindrical_trim_uses_the_short_boundary_arc() {
    let mut angles = vec![0.0, std::f64::consts::FRAC_PI_2];
    let (start, span) = circular_interval(&mut angles).unwrap();
    assert_eq!(start, 0.0);
    assert_eq!(span, std::f64::consts::FRAC_PI_2);
    assert!(circular_interval_contains(
        start,
        span,
        std::f64::consts::FRAC_PI_4,
        0.0
    ));
    assert!(!circular_interval_contains(
        start,
        span,
        std::f64::consts::PI,
        0.0
    ));
}

#[test]
fn cylindrical_trim_accepts_quantized_points_within_boundary_tolerance() {
    let start = 1.0;
    let span = 0.5;
    let tolerance = f64::EPSILON * 4096.0;

    assert!(circular_interval_contains(
        start,
        span,
        start - tolerance * 0.5,
        tolerance,
    ));
    assert!(circular_interval_contains(
        start,
        span,
        start + span + tolerance * 0.5,
        tolerance,
    ));
    assert!(!circular_interval_contains(
        start,
        span,
        start - tolerance * 2.0,
        tolerance,
    ));
}

#[test]
fn unique_nurbs_support_binds_exact_display_list_face() {
    let mut ir = model_with_body();
    let surface = test_nurbs_surface();
    let face = add_face(
        &mut ir,
        "nurbs-exact",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        test_nurbs_corners(&surface),
    );
    set_shell_faces(&mut ir, std::slice::from_ref(&face));
    let vertices = [(0.15, 0.2), (0.8, 0.2), (0.5, 0.8)]
        .map(|(u, v)| {
            cadmpeg_ir::eval::decode::nurbs_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &surface,
                u,
                v,
            )
            .unwrap()
            .get()
        })
        .to_vec();
    ir.model.tessellations.push(mesh_from(
        "synthetic:test:tessellation#nurbs-exact-mesh",
        vertices,
        vec![[0, 1, 2]],
    ));

    assert_eq!(
        assign_unique_surface_owners!(&mut ir).unwrap(),
        vec!["synthetic:test:tessellation#nurbs-exact-mesh"]
    );
    assert_eq!(ir.model.tessellations[0].of.faces(), vec![face]);
    assert_eq!(
        ir.model.tessellations[0].of.body().cloned(),
        Some(BodyId::mint("synthetic:test:body#body").expect("identity grammar"))
    );
    assert!(ir.model.tessellations[0].chordal_deflection().is_none());
}

#[test]
fn non_exact_nurbs_support_does_not_use_an_unbounded_cache_fit() {
    let mut ir = model_with_body();
    let surface = test_nurbs_surface();
    let face = add_face(
        &mut ir,
        "nurbs-cache",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        test_nurbs_corners(&surface),
    );
    set_shell_faces(&mut ir, &[face]);
    let samples =
        [(0.15, 0.2), (0.8, 0.2), (0.5, 0.8)].map(|(u, v)| test_nurbs_point_normal(&surface, u, v));
    let deflection = 0.02;
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#nurbs-cache-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                samples
                    .iter()
                    .map(|(point, normal)| point.translated(*normal, deflection))
                    .collect(),
                vec![[0, 1, 2]],
                Some(samples.iter().map(|(_, normal)| *normal).collect()),
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert!(assign_unique_surface_owners!(&mut ir).unwrap().is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());
    assert!(ir.model.tessellations[0].of.body().is_none());
    assert!(ir.model.tessellations[0].chordal_deflection().is_none());
}

#[test]
fn coincident_nurbs_supports_do_not_choose_a_display_list_face() {
    let mut ir = model_with_body();
    let surface = test_nurbs_surface();
    let corners = test_nurbs_corners(&surface);
    let first = add_face(
        &mut ir,
        "nurbs-coincident-first",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        corners,
    );
    let second = add_face(
        &mut ir,
        "nurbs-coincident-second",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        corners,
    );
    {
        for face in [first, second] {
            set_shell_faces(&mut ir, &[face]);
        }
    };
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#nurbs-ambiguous-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: [(0.15, 0.2), (0.8, 0.2), (0.5, 0.8)]
                    .map(|(u, v)| {
                        cadmpeg_ir::eval::decode::nurbs_surface_point(
                            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                            &surface,
                            u,
                            v,
                        )
                        .unwrap()
                        .get()
                    })
                    .to_vec(),
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert!(assign_unique_surface_owners!(&mut ir).unwrap().is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());
    assert!(ir.model.tessellations[0].of.body().is_none());
}

#[test]
fn coincident_nurbs_and_analytic_supports_do_not_fall_through_to_analytic_fit() {
    let mut ir = model_with_body();
    let surface = flat_test_nurbs_surface();
    let corners = test_nurbs_corners(&surface);
    let nurbs_face = add_face(
        &mut ir,
        "nurbs-plane-coincident",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        corners,
    );
    let plane_face = add_face(
        &mut ir,
        "plane-coincident",
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        corners,
    );
    {
        for face in [nurbs_face, plane_face] {
            set_shell_faces(&mut ir, &[face]);
        }
    };
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "synthetic:test:tessellation#nurbs-plane-ambiguous-mesh",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                [(0.15, 0.2), (0.8, 0.2), (0.5, 0.8)]
                    .map(|(u, v)| {
                        cadmpeg_ir::eval::decode::nurbs_surface_point(
                            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                            &surface,
                            u,
                            v,
                        )
                        .unwrap()
                        .get()
                    })
                    .to_vec(),
                vec![[0, 1, 2]],
                Some(vec![Vector3::new(0.0, 0.0, 1.0); 3]),
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );

    assert!(assign_unique_surface_owners!(&mut ir).unwrap().is_empty());
    assert!(ir.model.tessellations[0].of.faces().is_empty());
    assert!(ir.model.tessellations[0].of.body().is_none());
}

#[test]
fn circular_hole_excludes_crossing_triangles_but_allows_boundary_chords() {
    let trim = PlanarTrim {
        frame: PlaneFrame::new(
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        outer: Some(PlanarOuter::Polygon(TrimPolygon::new(vec![
            Point2::new(-3.0, -3.0),
            Point2::new(3.0, -3.0),
            Point2::new(3.0, 3.0),
            Point2::new(-3.0, 3.0),
        ]))),
        holes: vec![PlanarHole::Circle(CircularHole {
            center: Point2::new(0.0, 0.0),
            radius: 1.0,
        })],
        boundary_tolerance: 0.0,
    };
    let mesh = |vertices, triangle| {
        mesh_from("synthetic:test:tessellation#mesh", vertices, vec![triangle])
    };
    let boundary_chord = mesh(
        vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
        ],
        [0, 1, 2],
    );
    let crossing = mesh(
        vec![
            Point3::new(-2.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ],
        [0, 1, 2],
    );

    assert!(planar_contains_mesh!(trim, &boundary_chord, EPS_CONTAINS));
    assert!(!planar_contains_mesh!(trim, &crossing, EPS_CONTAINS));
}

#[test]
fn polygonal_planar_hole_excludes_inner_face_mesh() {
    let trim = PlanarTrim {
        frame: PlaneFrame::new(
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        outer: Some(PlanarOuter::Polygon(TrimPolygon::new(vec![
            Point2::new(-4.0, -4.0),
            Point2::new(4.0, -4.0),
            Point2::new(4.0, 4.0),
            Point2::new(-4.0, 4.0),
        ]))),
        holes: vec![PlanarHole::polygon(
            vec![
                Point2::new(-2.0, -2.0),
                Point2::new(2.0, -2.0),
                Point2::new(2.0, 2.0),
                Point2::new(-2.0, 2.0),
            ],
            EPS_DISPLAY_QUANTIZATION,
            &cadmpeg_core::decode::WorkBudget::new(usize::MAX),
        )
        .unwrap()],
        boundary_tolerance: 0.0,
    };
    let mesh =
        |vertices, triangles| mesh_from("synthetic:test:tessellation#mesh", vertices, triangles);
    let inner_face = mesh(
        vec![
            Point3::new(-2.0, -2.0, 0.0),
            Point3::new(2.0, -2.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(-2.0, 2.0, 0.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let outer_face = mesh(
        vec![
            Point3::new(-4.0, -4.0, 0.0),
            Point3::new(-3.0, -4.0, 0.0),
            Point3::new(-4.0, -3.0, 0.0),
        ],
        vec![[0, 1, 2]],
    );
    let exterior_boundary_chord = mesh(
        vec![
            Point3::new(-2.0, -2.0, 0.0),
            Point3::new(2.0, -2.0, 0.0),
            Point3::new(0.0, -4.0, 0.0),
        ],
        vec![[0, 1, 2]],
    );
    let interior_boundary_chord = mesh(
        vec![
            Point3::new(-2.0, -2.0, 0.0),
            Point3::new(2.0, -2.0, 0.0),
            Point3::new(4.0, 4.0, 0.0),
        ],
        vec![[0, 1, 2]],
    );

    assert!(!planar_contains_mesh!(
        trim,
        &inner_face,
        EPS_DISPLAY_QUANTIZATION
    ));
    assert!(planar_contains_mesh!(
        trim,
        &outer_face,
        EPS_DISPLAY_QUANTIZATION
    ));
    assert!(planar_contains_mesh!(
        trim,
        &exterior_boundary_chord,
        EPS_DISPLAY_QUANTIZATION
    ));
    assert!(!planar_contains_mesh!(
        trim,
        &interior_boundary_chord,
        EPS_DISPLAY_QUANTIZATION
    ));
}

#[test]
fn mixed_planar_holes_reject_overlap() {
    let polygon = vec![
        Point2::new(-2.0, -2.0),
        Point2::new(2.0, -2.0),
        Point2::new(2.0, 2.0),
        Point2::new(-2.0, 2.0),
    ];
    assert!(circle_overlaps_polygon(
        CircularHole {
            center: Point2::new(0.0, 0.0),
            radius: 1.0,
        },
        &polygon,
        EPS_DISPLAY_QUANTIZATION
    ));
    assert!(!circle_overlaps_polygon(
        CircularHole {
            center: Point2::new(4.0, 0.0),
            radius: 1.0,
        },
        &polygon,
        EPS_DISPLAY_QUANTIZATION
    ));
}

#[test]
fn decode_reports_display_list_geometry() {
    let f = sldprt_with_body_and_display_list(&triangle_body());
    let mut cur = Cursor::new(f);

    let result = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut cur, &DecodeOptions::default())
            .unwrap(),
    );
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(result.ir().model.tessellations[0].vertices().len(), 3);
    assert_eq!(result.ir().model.tessellations[0].vertices()[1].x, 1000.0);
    assert_eq!(
        result.ir().model.tessellations[0].triangles(),
        vec![[0, 1, 2]]
    );
    assert_eq!(result.ir().model.tessellations[0].strip_lengths(), vec![3]);
    assert_eq!(result.ir().model.tessellations[0].vertex_normals().len(), 3);
    assert_eq!(result.ir().model.tessellations[0].channels().len(), 6);
    assert_eq!(
        result.ir().model.tessellations[0].of.faces(),
        [result.ir().geometry.faces[0].id.clone()]
    );
    assert_eq!(
        result.ir().model.tessellations[0].of.body(),
        Some(&result.ir().geometry.bodies[0].id)
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code.taxonomy() == LossTaxonomy::ReferenceGraphNotClosed
            && loss.message.contains("DisplayLists tessellation")
    }));
    assert!(result
        .ir()
        .native_unknowns("sldprt")
        .unwrap()
        .iter()
        .any(|record| {
            result
                .source_fidelity()
                .annotations
                .provenance
                .get(record.id.as_str())
                .and_then(|note| note.tag.as_deref())
                == Some("displaylist_tessellation")
                && result
                    .source_fidelity()
                    .retained_record(record.id.as_str())
                    .is_some_and(|source| source.data().is_some())
        }));
}

#[test]
fn decode_reports_extended_header_display_list_geometry() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x41,
        "Contents/DisplayLists",
        &extended_display_list_payload(),
    ));
    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(result.ir().model.tessellations[0].triangles(), [[0, 1, 2]]);
}

#[test]
fn decode_rejects_incoherent_display_list_header_counts() {
    let mut payload = display_list_payload();
    let marker = b"uoTempFaceTessData_c";
    let header = payload
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .expect("face tessellation class")
        + marker.len();
    payload[header..header + 4].copy_from_slice(&2_u32.to_le_bytes());
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x41, "Contents/DisplayLists", &payload));

    let error = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect_err("an incoherent display-face header must refuse the decode");
    let text = error.to_string();
    assert!(
        text.contains("display-face table")
            && text.contains("header states 2 triangle(s) and 1 strip(s)")
            && text.contains("parsed mesh has 1 triangle(s) and 1 strip(s)"),
        "{text}"
    );
}

#[test]
fn decode_rejects_inconsistent_display_list_table() {
    let mut payload = display_list_payload();
    let marker = b"uoTempFaceTessData_c";
    let at = payload
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .unwrap()
        + marker.len()
        + 8
        + 16;
    payload[at..at + 4].copy_from_slice(&4u32.to_le_bytes());
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x41, "Contents/DisplayLists", &payload));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(result.ir().model.tessellations.is_empty());
}

#[test]
fn decode_rejects_nonfinite_display_list_values() {
    let mut payload = display_list_payload();
    let marker = b"uoTempFaceTessData_c";
    let position_data = payload
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .unwrap()
        + marker.len()
        + 8
        + 16
        + 4
        + 16;
    payload[position_data..position_data + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x41, "Contents/DisplayLists", &payload));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(result.ir().model.tessellations.is_empty());
}

#[test]
fn planar_boundary_accepts_bounded_ellipse_arcs() {
    const SAMPLE_TOLERANCE: f64 = 1.0e-4;
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let frame = plane_frame(surface.solved().expect("solved carrier")).unwrap();
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
        )
        .unwrap(),
    ));
    let (samples, boundary_tolerance) = planar_boundary_samples(
        &curve,
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        &surface,
        frame,
        crate::tessellation::BoundaryTolerance {
            tolerance: EPS_DISPLAY_QUANTIZATION,
            sampling_tolerance: SAMPLE_TOLERANCE,
        },
    )
    .unwrap();

    assert!(samples.len() > 1);
    assert!(boundary_tolerance <= SAMPLE_TOLERANCE);
    assert_eq!(samples.first(), Some(&Point2::new(2.0, 0.0)));
    assert!(shortest_arc_span(0.0, std::f64::consts::PI).is_none());
}

#[test]
fn planar_boundary_accepts_bounded_circle_arcs() {
    const SAMPLE_TOLERANCE: f64 = 1.0e-4;
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let frame = plane_frame(surface.solved().expect("solved carrier")).unwrap();
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    ));
    let (samples, boundary_tolerance) = planar_boundary_samples(
        &curve,
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
        &surface,
        frame,
        crate::tessellation::BoundaryTolerance {
            tolerance: EPS_DISPLAY_QUANTIZATION,
            sampling_tolerance: SAMPLE_TOLERANCE,
        },
    )
    .unwrap();

    assert!(samples.len() > 1);
    assert!(boundary_tolerance <= SAMPLE_TOLERANCE);
    assert_eq!(samples.first(), Some(&Point2::new(2.0, 0.0)));
}

mod geometry_predicates;

mod cone_supports;

mod planar_trim;

mod pole_box;

mod patch_boxes;

mod owner_fit;

mod edge_bands;

mod arc_trims;

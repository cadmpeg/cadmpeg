// SPDX-License-Identifier: Apache-2.0
//! Mesh lowering and normal computation.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, TessellationId};
use cadmpeg_ir::tessellation::TessellationMesh;
use cadmpeg_ir::CadIr;

use crate::bodies::{lower_context_body, BodySlot};
use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::RepresentationItemContent;
use crate::model::geom::{BaseTopology, CompressedBrepBody, TopoBody, TopoContext};
use crate::model::geomz::{
    CompressedBrep, CompressedConnex, CompressedCurve, CompressedCurveEnds, CompressedCurveKind,
    CompressedFace, CompressedFaceKind, CompressedLoop, CompressedShell,
};
use crate::model::tess::{
    ContentBaseTessData, FileStructureTessellation, Tess3d, Tess3dCompressed, TessFace, TessItem,
    VertexColors,
};
use crate::model::tree::{FileStructureTree, PartDefinition, RepresentationItem};
use crate::model::{FileStructureGeometry, PrcFileStructure, PrcStreamModel};

use super::normals::compute_crease_normals;
use super::solid::{compressed, plain, MeshError};
use super::{linked_faces, lower_stream_meshes};

fn test_id() -> TessellationId {
    TessellationId::mint("prc:test:tessellation#1").expect("valid identity")
}

fn face(id: u32) -> FaceId {
    FaceId::mint(format!("prc:test:face#{id}")).expect("valid identity")
}

fn with_context(test: impl FnOnce(&DecodeContext<'_>)) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).expect("context");
    test(&ctx);
}

#[test]
fn crease_angles_are_degrees() {
    // Two triangles sharing an edge, 30 degrees apart.
    let a = 30.0f64.to_radians();
    let points = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, -a.cos(), -a.sin()],
    ];
    let triangles = vec![[0, 1, 2], [0, 3, 1]];
    let sharp = compute_crease_normals(&points, &triangles, 1.0);
    assert_ne!(sharp.corner_normals[0][0], sharp.corner_normals[1][0]);
    let smooth = compute_crease_normals(&points, &triangles, 45.0);
    assert_eq!(smooth.corner_normals[0][0], smooth.corner_normals[1][0]);
}

#[test]
fn plain_mesh_scales_points_keeps_channels_and_links_faces() {
    let tess = Tess3d {
        base: ContentBaseTessData {
            is_calculated: false,
            // The last point is used by the face boundary only, the one before
            // it by nothing.
            coordinates: vec![
                0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 9.0, 9.0, 9.0, 2.0, 0.0, 0.0,
            ],
        },
        has_faces: true,
        normal_coordinates: vec![0.0, 0.0, 1.0],
        wire_indices: vec![0, 3, 12],
        // One textured triangle: normal, two texture coordinates, point.
        triangulated_indices: vec![0, 0, 2, 0, 0, 0x8000_0001, 2, 3, 0, 0, 2, 6],
        faces: vec![TessFace {
            used_entities_flag: 0x0200,
            start_triangulated: 0,
            triangulated_data: vec![1],
            number_of_textured_coordinate_indices: 2,
            sizes_wire: vec![3],
            vertex_colors: Some(VertexColors {
                is_rgba: false,
                is_segment_color: None,
                is_optimized: false,
                bytes: vec![255, 0, 0, 0, 255, 0, 0, 0, 255],
            }),
            ..TessFace::default()
        }],
        texture_coordinates: vec![0.0, 0.0, 1.0, 0.5],
        ..Tess3d::default()
    };
    with_context(|ctx| {
        let mut losses = Vec::new();
        let built = plain(ctx, &tess, 10.0, "test", &mut losses)
            .expect("lowers")
            .expect("has triangles");
        let body = cadmpeg_ir::ids::BodyId::mint("prc:test:body#1").expect("valid identity");
        let mesh = built
            .finish(test_id(), Some((body, vec![Some(face(10))])))
            .expect("mesh");
        assert_eq!(mesh.triangle_count(), 1);
        assert_eq!(mesh.vertex_count(), 4);
        assert_eq!(mesh.triangle_groups()[0].face, Some(face(10)));
        assert_eq!(mesh.texture_coordinates().len(), 2);
        assert_eq!(mesh.colors().expect("colours").values.len(), 3);
        assert_eq!(mesh.feature_edges().len(), 2);
        let max_x = mesh
            .vertices()
            .iter()
            .map(|p| p.get().x)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((max_x - 20.0).abs() < 1e-9);
        // The second channel's negative index.
        assert!(matches!(
            &losses[..],
            [note] if PrcLossCode::TessellationTextureIncomplete.matches(note)
        ));
    });
}

#[test]
fn an_index_past_its_array_is_refused() {
    let tess = Tess3d {
        base: ContentBaseTessData {
            is_calculated: false,
            coordinates: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        },
        normal_coordinates: vec![0.0, 0.0, 1.0],
        triangulated_indices: vec![0, 0, 0, 3, 0, 9],
        faces: vec![TessFace {
            used_entities_flag: 0x0002,
            triangulated_data: vec![1],
            ..TessFace::default()
        }],
        ..Tess3d::default()
    };
    with_context(|ctx| {
        assert!(matches!(
            plain(ctx, &tess, 1.0, "test", &mut Vec::new()),
            Err(MeshError::Invalid(_))
        ));
        let stream = PrcStreamModel {
            file_structures: vec![PrcFileStructure {
                tessellation: Some(FileStructureTessellation {
                    items: vec![TessItem::Solid(tess.clone())],
                    ..FileStructureTessellation::default()
                }),
                ..PrcFileStructure::default()
            }],
            ..PrcStreamModel::default()
        };
        let mut losses = Vec::new();
        lower_stream_meshes(ctx, &mut CadIr::empty(), 0, &stream, 1.0, &mut losses)
            .expect("lowers the rest");
        assert!(matches!(
            &losses[..],
            [note] if PrcLossCode::TessellationInvalid.matches(note)
        ));
    });
}

#[test]
fn compressed_mesh_with_sharp_edges_keeps_shared_points() {
    let tess = Tess3dCompressed {
        has_faces: true,
        tolerance: 0.5,
        origin: Some([0.0, 0.0, 0.0]),
        points: vec![0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2],
        edge_status: vec![1, 0],
        triangle_faces: vec![0, 1],
        point_is_reference: vec![false; 4],
        must_recalculate_normals: true,
        normal_is_reversed: vec![false, false],
        crease_angle: Some(0.0),
        normal_recalculation_flags: Some(0),
        all_faces_have_texture: true,
        ..Tess3dCompressed::default()
    };
    with_context(|ctx| {
        let mesh = compressed(ctx, &tess, 2.0, "test", &mut Vec::new())
            .expect("lowers")
            .expect("has triangles")
            .finish(test_id(), None)
            .expect("mesh");
        assert!(matches!(
            mesh.mesh(),
            TessellationMesh::CornerShadedList { .. }
        ));
        assert_eq!(mesh.triangle_count(), 2);
        assert_eq!(mesh.vertex_count(), 4);
    });
}

#[test]
fn a_face_without_colours_in_a_coloured_mesh_is_reported() {
    let triangle = |start, colors| TessFace {
        used_entities_flag: 0x0002,
        start_triangulated: start,
        triangulated_data: vec![1],
        vertex_colors: colors,
        ..TessFace::default()
    };
    let tess = Tess3d {
        base: ContentBaseTessData {
            is_calculated: false,
            coordinates: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        },
        has_faces: true,
        normal_coordinates: vec![0.0, 0.0, 1.0],
        triangulated_indices: vec![0, 0, 0, 3, 0, 6, 0, 0, 0, 3, 0, 6],
        faces: vec![
            triangle(
                0,
                Some(VertexColors {
                    is_rgba: false,
                    is_segment_color: None,
                    is_optimized: false,
                    bytes: vec![255, 0, 0, 0, 255, 0, 0, 0, 255],
                }),
            ),
            triangle(6, None),
        ],
        ..Tess3d::default()
    };
    with_context(|ctx| {
        let mut losses = Vec::new();
        plain(ctx, &tess, 1.0, "test", &mut losses)
            .expect("lowers")
            .expect("has triangles");
        assert!(matches!(
            &losses[..],
            [note] if PrcLossCode::TessellationVertexColorsUnsupported.matches(note)
        ));
    });
}

/// A compressed body of one shell with a triangle at each height `0..4`, stored
/// in height order. The face at height 3 has no surface that can be built. The
/// shell lists its faces in the order `listed`.
fn compressed_body(listed: Option<Vec<usize>>) -> TopoBody {
    let mut brep = CompressedBrep {
        content_base: BaseTopology::default(),
        bbox_behavior: 0,
        tolerance: 0.001,
        ref_bits: 4,
        iso_vertex_refs: 0,
        iso_edge_refs: 0,
        vertices: Vec::new(),
        vertex_tolerances: Vec::new(),
        curves: Vec::new(),
        faces: Vec::new(),
        face_base_topos: Vec::new(),
        connexes: vec![CompressedConnex {
            shells: vec![CompressedShell {
                single_face: false,
                face_indices: (0..4).collect(),
                is_iso_flags: Vec::new(),
                shell_order: listed,
            }],
        }],
        warnings: Vec::new(),
    };
    for height in 0..4_u8 {
        let z = f64::from(height);
        let first = brep.vertices.len();
        brep.vertices
            .extend([[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]]);
        let curve = brep.curves.len();
        brep.curves.extend((0..3).map(|side| CompressedCurve {
            kind: CompressedCurveKind::Line,
            ends: CompressedCurveEnds::Vertices {
                start: first + side,
                end: first + (side + 1) % 3,
            },
        }));
        let kind = if height == 3 {
            CompressedFaceKind::AnaCylinder {
                axis_point: [0.0; 3],
                axis_direction: [0.0; 3],
            }
        } else {
            CompressedFaceKind::AnaPlane {
                nx: 0.0,
                ny: 0.0,
                positive_z: true,
            }
        };
        brep.faces.push(CompressedFace {
            kind,
            shell_index: 0,
            orientation_surface_with_shell: true,
            is_trimmed: true,
            loops: vec![CompressedLoop {
                orientation_with_surface: true,
                curves: (curve..curve + 3).collect(),
            }],
            common_vertex: None,
        });
    }
    TopoBody::BrepDataCompressed(CompressedBrepBody {
        tolerance: 0.001,
        brep: Some(Box::new(brep)),
        ..CompressedBrepBody::default()
    })
}

/// The height of the exact face that each face group of the body's mesh is
/// linked to, in face group order.
fn linked_heights(listed: Option<Vec<usize>>) -> Vec<Option<f64>> {
    let topo = TopoContext {
        tolerance: 0.001,
        bodies: vec![compressed_body(listed)],
        ..TopoContext::default()
    };
    // Four mesh faces of one triangle each.
    let mesh = Tess3d {
        base: ContentBaseTessData {
            is_calculated: false,
            coordinates: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        },
        has_faces: true,
        normal_coordinates: vec![0.0, 0.0, 1.0],
        triangulated_indices: [0, 0, 0, 3, 0, 6].repeat(4),
        faces: (0..4)
            .map(|face| TessFace {
                used_entities_flag: 0x0002,
                start_triangulated: face * 6,
                triangulated_data: vec![1],
                ..TessFace::default()
            })
            .collect(),
        ..Tess3d::default()
    };
    let item = RepresentationItem::BrepModel {
        content: RepresentationItemContent {
            biased_index_tessellation: 1,
            ..RepresentationItemContent::default()
        },
        exact_geometry: Some((1, 1)),
        is_closed: false,
        user_data_bits: 0,
    };
    let stream = PrcStreamModel {
        file_structures: vec![PrcFileStructure {
            tree: Some(FileStructureTree {
                parts: vec![PartDefinition {
                    representation_items: vec![item],
                    ..PartDefinition::default()
                }],
                ..FileStructureTree::default()
            }),
            tessellation: Some(FileStructureTessellation {
                items: vec![TessItem::Solid(mesh)],
                ..FileStructureTessellation::default()
            }),
            geometry: Some(FileStructureGeometry {
                contexts: vec![topo.clone()],
                ..FileStructureGeometry::default()
            }),
            ..PrcFileStructure::default()
        }],
        ..PrcStreamModel::default()
    };
    let mut heights = Vec::new();
    with_context(|ctx| {
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let slot = BodySlot {
            stream: 0,
            file_structure: 0,
            context: 0,
            body: 0,
        };
        lower_context_body(ctx, slot, 1.0, &topo, &mut ir.geometry, &mut losses)
            .expect("lowers the body");
        let meshes = lower_stream_meshes(ctx, &mut ir, 0, &stream, 1.0, &mut losses)
            .expect("lowers the mesh");
        let mesh = meshes.meshes.values().next().expect("one mesh");
        heights = mesh
            .triangle_groups()
            .iter()
            .map(|group| {
                let face = ir
                    .geometry
                    .faces
                    .iter()
                    .find(|face| Some(&face.id) == group.face.as_ref())?;
                let surface = ir.geometry.surfaces.iter().find(|s| s.id == face.surface)?;
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
                    &surface.geometry
                else {
                    panic!("a plane");
                };
                Some(plane.origin().get().z)
            })
            .collect();
    });
    heights
}

#[test]
fn compressed_mesh_faces_link_in_shell_order_past_a_face_without_a_surface() {
    assert_eq!(
        linked_heights(Some(vec![2, 3, 0, 1])),
        [Some(2.0), None, Some(0.0), Some(1.0)]
    );
}

#[test]
fn a_compressed_shell_without_a_stated_face_order_links_no_face() {
    assert_eq!(linked_heights(None), [None; 4]);
}

#[test]
fn a_body_may_have_faces_after_a_mesh_that_states_no_face_count() {
    let faces = (0..3)
        .map(|index| ids::face_id(0, 0, 0, 0, index).expect("face id"))
        .collect();
    let link = |stated| linked_faces((0, 0, 0, 0), 2, stated, &faces).expect("link");
    assert_eq!(link(false).iter().flatten().count(), 2);
    assert_eq!(link(true).iter().flatten().count(), 0);
}

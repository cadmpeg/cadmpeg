// SPDX-License-Identifier: Apache-2.0
//! Mesh lowering and normal computation.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::ids::{FaceId, TessellationId};
use cadmpeg_ir::tessellation::TessellationMesh;

use crate::model::tess::{ContentBaseTessData, Tess3d, Tess3dCompressed, TessFace, VertexColors};

use super::normals::compute_crease_normals;
use super::solid::{compressed, plain};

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
        assert_eq!(losses.len(), 1);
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
        assert!(plain(ctx, &tess, 1.0, "test", &mut Vec::new()).is_err());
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

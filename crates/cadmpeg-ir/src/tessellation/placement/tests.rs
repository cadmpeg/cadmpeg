// SPDX-License-Identifier: Apache-2.0
use crate::math::{Point3, Vector3};
use crate::tessellation::{
    ChannelAddressing, ColorAddressing, MeshColors, MeshPlacementError, ShadedTriangle,
    ShadedVertex, Strip, Strips, Tessellation, TessellationChannel, TessellationId,
    TessellationMesh, TextureCoordinateAddressing, TextureCoordinates, WindingFrame,
};
use crate::topology::Color;
use crate::transform::Transform;
use crate::units::{FinitePoint2, FiniteVector3};

/// The mirror `x -> -x` times two, moved by 10 along x.
fn mirror() -> Transform {
    Transform::affine([
        [-2.0, 0.0, 0.0, 10.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("finite")
}

fn corners() -> Vec<Point3> {
    vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
    ]
}

fn up() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn shaded(position: Point3) -> ShadedVertex {
    ShadedVertex {
        position,
        normal: up(),
    }
}

fn tessellation(mesh: TessellationMesh) -> Tessellation {
    tessellation_with(mesh, Vec::new())
}

fn tessellation_with(mesh: TessellationMesh, channels: Vec<TessellationChannel>) -> Tessellation {
    Tessellation::new(
        TessellationId::mint("test:mesh:tessellation#0").expect("valid identity"),
        mesh,
        channels,
    )
    .expect("a valid mesh")
}

fn quad() -> TessellationMesh {
    TessellationMesh::ShadedList {
        vertices: corners().into_iter().map(shaded).collect(),
        triangles: vec![[0, 1, 2], [2, 1, 3]],
    }
}

/// The normal that the corner order of each triangle gives.
fn facings(mesh: &Tessellation) -> Vec<Vector3> {
    let vertices = mesh.vertices();
    mesh.triangles()
        .into_iter()
        .map(|triangle| {
            let [first, second, third] = triangle
                .map(|index| vertices[usize::try_from(index).expect("a small index")].get());
            second
                .vector_from(first)
                .cross(third.vector_from(first))
                .unit()
                .expect("a triangle with an area")
        })
        .collect()
}

#[test]
fn a_mirrored_mesh_keeps_its_triangles_on_the_side_of_its_normals() {
    let strip = Strip::new(corners().into_iter().map(shaded).collect()).expect("a strip");
    let strips = TessellationMesh::ShadedStrips {
        strips: Strips::new(vec![strip]).expect("strips"),
    };
    for mesh in [quad(), strips] {
        let source = tessellation(mesh);
        let turned = source
            .triangles()
            .into_iter()
            .map(|[first, second, third]| [first, third, second])
            .collect::<Vec<_>>();
        let placed = source
            .placed(mirror(), WindingFrame::Mesh)
            .expect("a finite placement");
        assert_eq!(placed.vertices()[1].get(), Point3::new(8.0, 0.0, 0.0));
        assert_eq!(placed.vertex_count(), 4);
        assert_eq!(placed.triangles(), turned);
        assert_eq!(facings(&placed), [up(), up()]);
        assert_eq!(
            placed.vertex_normals(),
            vec![FiniteVector3::new(up()).expect("finite"); 4]
        );
    }
}

#[test]
fn a_source_that_states_the_placed_order_keeps_it() {
    let placed = tessellation(quad())
        .placed(mirror(), WindingFrame::Placed)
        .expect("a finite placement");
    assert_eq!(placed.triangles(), [[0, 1, 2], [2, 1, 3]]);
}

#[test]
fn a_placement_that_keeps_orientation_keeps_the_mesh_form() {
    let strips = TessellationMesh::Strips {
        strips: Strips::new(vec![Strip::new(corners()).expect("a strip")]).expect("strips"),
    };
    let half_turn = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ])
    .expect("finite");
    let placed = tessellation(strips)
        .placed(half_turn, WindingFrame::Mesh)
        .expect("a finite placement");
    assert_eq!(placed.strip_lengths(), [4]);
    assert_eq!(placed.vertices()[3].get(), Point3::new(-1.0, -1.0, 5.0));
}

#[test]
fn corner_data_turns_with_its_triangle() {
    let along = |x: f64| Vector3::new(x, 0.0, 1.0).unit().expect("a direction");
    let mesh = TessellationMesh::CornerShadedList {
        vertices: corners(),
        triangles: vec![ShadedTriangle {
            corners: [0, 1, 2],
            normals: [along(0.0), along(1.0), along(2.0)],
        }],
    };
    let channel = TessellationChannel::new(
        ChannelAddressing::Corner {
            indices: vec![0, 1, 2],
        },
        1,
        crate::codec_name!("test:corner"),
        None,
        vec![10, 11, 12],
    )
    .expect("a channel");
    let color = |red: f64| Color::new(red, 0.0, 0.0, 1.0).expect("a colour");
    let coordinates = [0.0, 0.25, 0.5]
        .map(|u| FinitePoint2::new(crate::math::Point2::new(u, 0.0)).expect("finite"));
    let placed = tessellation_with(mesh, vec![channel])
        .with_texture_coordinates(vec![TextureCoordinates {
            name: cadmpeg_core::text::NonBlankString::new("map".to_owned()).expect("a name"),
            addressing: TextureCoordinateAddressing::Corner,
            values: coordinates.to_vec(),
        }])
        .expect("texture coordinates")
        .with_colors(Some(MeshColors {
            addressing: ColorAddressing::Corner,
            values: vec![color(0.0), color(0.5), color(1.0)],
        }))
        .expect("colours")
        .placed(mirror(), WindingFrame::Mesh)
        .expect("a finite placement");
    assert_eq!(placed.triangles(), [[0, 2, 1]]);
    let mirrored = |x: f64| FiniteVector3::new(along(-x)).expect("finite");
    for (normal, expected) in
        placed
            .per_corner_normals()
            .into_iter()
            .zip([mirrored(0.0), mirrored(2.0), mirrored(1.0)])
    {
        assert!((normal.get() - expected.get()).norm() <= 2.0 * f64::EPSILON);
    }
    assert_eq!(placed.channels()[0].indices(), [0, 2, 1]);
    assert_eq!(
        placed.texture_coordinates()[0].values,
        [coordinates[0], coordinates[2], coordinates[1]]
    );
    assert_eq!(
        placed.colors().expect("colours").values,
        [color(0.0), color(1.0), color(0.5)]
    );
}

#[test]
fn a_normal_takes_the_inverse_transpose_and_unit_length() {
    let flatten = |scale: f64| {
        Transform::affine([
            [scale, 0.0, 0.0, 0.0],
            [0.0, scale, 0.0, 0.0],
            [0.0, 0.0, 0.5 * scale, 0.0],
        ])
        .expect("finite")
    };
    let normal = Vector3::new(3.0, 0.0, 3.0);
    for scale in [1.0, 1.0e-120, 1.0e120] {
        let placed = tessellation(TessellationMesh::ShadedList {
            vertices: corners()
                .into_iter()
                .map(|position| ShadedVertex { position, normal })
                .collect(),
            triangles: vec![[0, 1, 2]],
        })
        .placed(flatten(scale), WindingFrame::Mesh)
        .expect("a finite placement");
        let expected = Vector3::new(1.0, 0.0, 2.0).unit().expect("a direction");
        assert!((placed.vertex_normals()[0].get() - expected).norm() <= 2.0 * f64::EPSILON);
    }
}

#[test]
fn a_zero_normal_stays_zero_and_a_singular_placement_places_no_normal() {
    let zero = Vector3::new(0.0, 0.0, 0.0);
    let mesh = |normal| {
        tessellation(TessellationMesh::ShadedList {
            vertices: corners()
                .into_iter()
                .map(|position| ShadedVertex { position, normal })
                .collect(),
            triangles: vec![[0, 1, 2]],
        })
    };
    let placed = mesh(zero)
        .placed(mirror(), WindingFrame::Mesh)
        .expect("a finite placement");
    assert_eq!(placed.vertex_normals()[0].get(), zero);
    let flat = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ])
    .expect("finite");
    assert_eq!(
        mesh(up()).placed(flat, WindingFrame::Mesh),
        Err(MeshPlacementError::Normal)
    );
}

#[test]
fn the_deflection_takes_the_greatest_stretch() {
    let stretched = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 3.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("finite");
    let placed = tessellation(quad())
        .with_chordal_deflection(Some(0.5))
        .expect("a deflection")
        .placed(stretched, WindingFrame::Mesh)
        .expect("a finite placement");
    let deflection = placed.chordal_deflection().expect("a deflection").get();
    assert!((deflection - 1.5).abs() <= 4.0 * f64::EPSILON);
}

#[test]
fn a_vertex_outside_the_finite_range_is_not_placed() {
    let huge = Transform::affine([
        [f64::MAX, 0.0, 0.0, f64::MAX],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("finite");
    assert_eq!(
        tessellation(quad()).placed(huge, WindingFrame::Mesh),
        Err(MeshPlacementError::Vertex)
    );
}

// SPDX-License-Identifier: Apache-2.0
//! `ON_SubD` payloads read back through the decoder to the cage they state.

use cadmpeg_ir::ids::SubdId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::subd::{
    SubdCage, SubdEdge, SubdPlaneFrame, SubdScheme, SubdSymmetry, SubdSymmetryKind, SubdVertexTag,
};
use cadmpeg_ir::transform::Transform;

use super::{control_mesh, payload, reflection, unheld, Unheld};
use crate::chunks::ArchiveVersion;
use crate::settings::MillimeterScale;
use crate::test_support::two_quad_cage;
use crate::RhinoArchiveVersion;

fn read_back(cage: &SubdCage, version: RhinoArchiveVersion) -> (SubdCage, Vec<Unheld>) {
    let reflection = reflection(cage, None, version);
    let written = payload(cage, reflection, version).expect("the payload is written");
    assert_eq!(written.direct, [1]);
    let decoded = crate::subd::decode(
        &written.body,
        0..written.body.len(),
        ArchiveVersion::from_word(version.value()),
        crate::subd::SubdDecodeOptions {
            writer_version: None,
            scale: MillimeterScale::IDENTITY,
            id: SubdId::mint("test:rhino:subd#written").expect("identity grammar"),
        },
    )
    .expect("the payload decodes")
    .expect("the payload holds a SubDimple");
    assert_eq!(decoded.warnings.messages().count(), 0);
    assert!(decoded.unmapped.is_empty(), "{:?}", decoded.unmapped);
    (
        decoded.surface.cage,
        unheld(
            cage,
            SubdScheme::CatmullClark,
            reflection.is_some(),
            version,
        ),
    )
}

fn reflected(cage: &SubdCage) -> SubdCage {
    let plane = SubdPlaneFrame::new(
        Point3::new(1.0, 0.5, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    )
    .expect("an orthonormal frame");
    let symmetry = SubdSymmetry::new(
        SubdSymmetryKind::Correspondence {},
        plane,
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
    .expect("a symmetry");
    SubdCage::new(
        cage.vertices().to_vec(),
        cage.edges().to_vec(),
        cage.faces().to_vec(),
        vec![symmetry],
    )
    .expect("a valid cage")
}

#[test]
fn a_cage_of_no_vertex_reads_back_empty() {
    let cage = SubdCage::default();
    assert_eq!(
        read_back(&cage, RhinoArchiveVersion::V8),
        (cage, Vec::new())
    );
}

#[test]
fn a_control_mesh_fans_a_face_of_more_than_four_sides() {
    use cadmpeg_ir::subd::{SubdEdgeTag, SubdEdgeUse, SubdFace, SubdVertex};
    let corners = [[0.0, 0.0], [2.0, 0.0], [3.0, 1.0], [1.0, 2.0], [-1.0, 1.0]];
    let vertices = corners
        .iter()
        .map(|&[x, y]| {
            SubdVertex::new(
                cadmpeg_ir::math::Point3::new(x, y, 0.0),
                SubdVertexTag::Corner,
                None,
            )
            .expect("a finite vertex")
        })
        .collect();
    let edges = (0..5_u32)
        .map(|index| {
            SubdEdge::new(
                [index, (index + 1) % 5],
                [0.0, 0.0],
                SubdEdgeTag::Crease,
                None,
                [0.0, 0.0],
            )
            .expect("a valid edge")
        })
        .collect();
    let face = SubdFace::from_edge_uses(
        (0..5)
            .map(|edge| SubdEdgeUse {
                edge,
                reversed: false,
            })
            .collect(),
    )
    .expect("a valid face");
    let cage = SubdCage::new(vertices, edges, vec![face], Vec::new()).expect("a valid cage");
    let mesh = control_mesh(&cage).expect("the control net is a mesh");
    assert_eq!(mesh.faces, [[0, 1, 2, 2], [0, 2, 3, 3], [0, 3, 4, 4]]);
    assert!(mesh.fanned);
}

#[test]
fn an_archive_70_payload_holds_a_reflection_symmetry() {
    let cage = reflected(&two_quad_cage());
    assert_eq!(
        reflection(&cage, None, RhinoArchiveVersion::V7),
        Some([1.0, 0.0, 0.0, -1.0])
    );
    for version in [RhinoArchiveVersion::V7, RhinoArchiveVersion::V8] {
        let (decoded, unheld) = read_back(&cage, version);
        assert_eq!(decoded.vertices(), cage.vertices(), "{version:?}");
        let [symmetry] = decoded.symmetries() else {
            panic!("the reflection reads back");
        };
        assert_eq!(*symmetry.kind(), SubdSymmetryKind::Correspondence {});
        assert_eq!(symmetry.plane.origin().get(), Point3::new(1.0, 0.0, 0.0));
        assert_eq!(
            reflection(&decoded, None, version),
            Some([1.0, 0.0, 0.0, -1.0])
        );
        assert!(!unheld.contains(&Unheld::Symmetries), "{version:?}");
    }
}

#[test]
fn an_archive_60_payload_names_its_symmetries() {
    let cage = reflected(&two_quad_cage());
    assert_eq!(reflection(&cage, None, RhinoArchiveVersion::V6), None);
    let (_, unheld) = read_back(&cage, RhinoArchiveVersion::V6);
    assert!(unheld.contains(&Unheld::Symmetries), "{unheld:?}");
}

#[test]
fn a_rigid_placement_moves_the_reflection_plane() {
    let cage = reflected(&two_quad_cage());
    let turn = Transform::affine([
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .expect("an affine placement");
    assert_eq!(
        reflection(&cage, Some(turn), RhinoArchiveVersion::V8),
        Some([0.0, 1.0, 0.0, -1.0])
    );
    let stretch = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("an affine placement");
    assert_eq!(
        reflection(&cage, Some(stretch), RhinoArchiveVersion::V8),
        None
    );
}

/// Four unit squares about a vertex of the tag `tag`, with creases on the
/// first `creases` edges at it. The outer boundary is one crease.
fn four_square_cage(tag: SubdVertexTag, creases: usize) -> SubdCage {
    use cadmpeg_ir::subd::{SubdEdgeTag, SubdEdgeUse, SubdFace, SubdVertex};
    let ring = [
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [-1.0, 1.0],
        [-1.0, 0.0],
        [-1.0, -1.0],
        [0.0, -1.0],
        [1.0, -1.0],
    ];
    let vertex = |[x, y]: [f64; 2], tag| {
        SubdVertex::new(Point3::new(x, y, 0.0), tag, None).expect("a finite vertex")
    };
    let vertices = std::iter::once(vertex([0.0, 0.0], tag))
        .chain(ring.map(|at| vertex(at, SubdVertexTag::Crease)))
        .collect();
    let edge = |ends, tag| {
        SubdEdge::new(ends, [0.0; 2], tag, None, None::<[f64; 2]>).expect("a valid edge")
    };
    let mut edges = (0..4_u32)
        .zip(0..)
        .map(|(spoke, position): (u32, usize)| {
            let smooth = if tag == SubdVertexTag::Smooth {
                SubdEdgeTag::Smooth
            } else {
                SubdEdgeTag::SmoothX
            };
            edge(
                [0, 2 * spoke + 1],
                if position < creases {
                    SubdEdgeTag::Crease
                } else {
                    smooth
                },
            )
        })
        .collect::<Vec<_>>();
    edges.extend((0..8_u32).map(|side| edge([side + 1, (side + 1) % 8 + 1], SubdEdgeTag::Crease)));
    let faces = (0..4_u32)
        .map(|spoke| {
            let uses = [
                (spoke, false),
                (4 + 2 * spoke, false),
                (5 + 2 * spoke, false),
                ((spoke + 1) % 4, true),
            ];
            SubdFace::from_edge_uses(
                uses.map(|(edge, reversed)| SubdEdgeUse { edge, reversed })
                    .to_vec(),
            )
            .expect("a valid face")
        })
        .collect();
    SubdCage::new(vertices, edges, faces, Vec::new()).expect("a valid cage")
}

#[test]
fn an_unstated_sector_coefficient_is_that_of_its_sector() {
    // The coefficient is 1/2 + cos(angle / faces) / 3 (§5.6). The angle is a
    // turn at a dart, a half turn at a crease, and the angle between the
    // creases at a corner, or a half turn where the corner has one crease.
    // Each outer end has two faces and a half turn.
    let third_of = |angle: f64| 0.5 + angle.cos() / 3.0;
    let right = std::f64::consts::FRAC_PI_2;
    for (tag, creases, expected) in [
        (SubdVertexTag::Smooth, 0, 0.0),
        (SubdVertexTag::Dart, 1, 0.5),
        (SubdVertexTag::Corner, 2, third_of(right / 3.0)),
        (SubdVertexTag::Corner, 1, third_of(2.0 * right / 4.0)),
    ] {
        let (written, _) = read_back(&four_square_cage(tag, creases), RhinoArchiveVersion::V8);
        for (index, edge) in written.edges().iter().take(4).enumerate() {
            let values = edge
                .sector_coefficients()
                .expect("written coefficients")
                .map(cadmpeg_ir::scalar::FiniteReal::get);
            let expected = if index < creases {
                [0.0, 0.0]
            } else {
                [expected, 0.5]
            };
            for (value, expected) in values.into_iter().zip(expected) {
                assert!(
                    (value - expected).abs() < 1.0e-12,
                    "{tag:?} edge {index}: {values:?}"
                );
            }
        }
    }
}

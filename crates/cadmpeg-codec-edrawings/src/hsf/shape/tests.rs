// SPDX-License-Identifier: Apache-2.0
//! Shell decoding contracts.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use crate::dialect::Grammar;

use super::{append_decoded, append_shell, apply, determinant, MeshData, Placement, ShellError};
use crate::hsf::shape::MILLIMETRES_PER_METRE;
use crate::hsf::tree::{Object, SegmentTree, StoredObject};
use crate::test_support::hsf::{matrix, Item, ModelSpec, IDENTITY};

fn collect_tree(bytes: &[u8]) -> SegmentTree<'_> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    SegmentTree::collect(&ctx, View::over_retained(bytes), Grammar::new(19, 10)).unwrap()
}

const LIMITS: (usize, usize) = (1 << 20, 1 << 20);

fn one_body(items: Vec<Item>) -> Vec<u8> {
    ModelSpec::one_part("doc", "assempart0", "p", items, None).stream()
}

fn quad(z: f32) -> Item {
    Item::Shell {
        points: vec![[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]],
        strips: vec![vec![0, 1, 3, 2]],
    }
}

#[test]
fn the_row_vector_matrix_maps_basis_rows() {
    let m = matrix(
        [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        [0.5, 0.0, 0.0],
    );
    assert_eq!(apply(&m, [1.0, 0.0, 0.0]), [0.5, 1.0, 0.0]);
    assert_eq!(apply(&m, [0.0, 1.0, 0.0]), [0.5, 0.0, 1.0]);
    assert_eq!(apply(&m, [0.0, 0.0, 1.0]), [1.5, 0.0, 0.0]);
    assert_eq!(determinant(&m), 1.0);
    assert_eq!(
        determinant(&matrix(
            [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [0.0; 3]
        )),
        -1.0
    );
}

#[test]
fn an_instance_applies_its_affine_to_the_source_points() {
    let m = matrix(
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [2.0, 0.0, 0.0],
    );
    let bytes = one_body(vec![
        quad(0.0),
        Item::Instance {
            source: 0,
            matrix: m,
        },
    ]);
    let tree = collect_tree(&bytes);
    let mut mesh = MeshData::default();
    append_shell(&tree, 5, None, MILLIMETRES_PER_METRE, LIMITS, &mut mesh).unwrap();
    assert_eq!(mesh.positions.first().unwrap()[0], 2000.0);
    assert_eq!(mesh.positions.get(1).unwrap()[0], 1000.0);
    assert_eq!(mesh.triangles, [[0, 1, 3], [3, 1, 2]]);
}

#[test]
fn the_normals_of_an_instance_point_out_of_its_mapped_triangles() {
    let up = [[0.0, 0.0, 1.0]; 3];
    for linear in [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        [[0.0, 2.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.5, 1.0]],
    ] {
        let affine = matrix(linear, [2.0, 0.0, 0.0]);
        for world in [
            None,
            Some(matrix(
                [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
                [0.0; 3],
            )),
        ] {
            let mut mesh = MeshData::default();
            append_decoded(
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[0, 1, 2]],
                Some(up.to_vec()),
                Placement {
                    affine: Some(&affine),
                    world: world
                        .as_ref()
                        .and_then(|matrix| super::super::structure::column_transform(matrix, 1.0)),
                    unit_scale: 1.0,
                },
                LIMITS,
                &mut mesh,
            )
            .unwrap();
            let [a, b, c] = mesh.triangles[0].map(|i| mesh.positions[usize::try_from(i).unwrap()]);
            let edge = |to: [f64; 3]| [to[0] - a[0], to[1] - a[1], to[2] - a[2]];
            let facing = cadmpeg_ir::math::array::cross(edge(b), edge(c));
            let normal = mesh.normals.unwrap()[0];
            let along: f64 = facing.iter().zip(normal).map(|(f, n)| f * n).sum();
            assert!(along > 0.0, "{linear:?} {world:?}");
        }
    }
}

#[test]
fn bad_shells_report_their_reason() {
    let outside = Item::Shell {
        points: vec![[0.0; 3]; 3],
        strips: vec![vec![0, 1, 3]],
    };
    let overrun = Item::Shell {
        points: vec![[0.0; 3]; 3],
        strips: vec![vec![0, 1, 2]],
    };
    let bytes = one_body(vec![
        outside,
        overrun,
        Item::Instance {
            source: 9,
            matrix: IDENTITY,
        },
    ]);
    let mut tree = collect_tree(&bytes);
    let mut mesh = MeshData::default();
    assert_eq!(
        append_shell(&tree, 4, None, MILLIMETRES_PER_METRE, LIMITS, &mut mesh),
        Err(ShellError::Index)
    );
    assert_eq!(
        append_shell(&tree, 99, None, MILLIMETRES_PER_METRE, LIMITS, &mut mesh),
        Err(ShellError::Missing)
    );
    assert_eq!(
        append_shell(&tree, 6, None, MILLIMETRES_PER_METRE, LIMITS, &mut mesh),
        Err(ShellError::Missing)
    );
    assert_eq!(
        append_shell(&tree, 5, None, MILLIMETRES_PER_METRE, (2, 2), &mut mesh),
        Err(ShellError::TooLarge)
    );
    assert!(mesh.positions.is_empty());
    if let Some(StoredObject {
        object: Object::Shell(stored),
        ..
    }) = tree.objects.get_mut(&5)
    {
        stored.shell.faces = crate::hsf::walk::Faces::List {
            width: 8,
            values: &[5, 0, 1],
        };
    }
    assert_eq!(
        append_shell(&tree, 5, None, MILLIMETRES_PER_METRE, LIMITS, &mut mesh),
        Err(ShellError::FaceList)
    );
}

#[test]
fn box_shells_decode_to_outward_triangles() {
    let bytes = one_body(crate::test_support::hsf::box_shells([0.01; 3]));
    let tree = collect_tree(&bytes);
    let mut mesh = MeshData::default();
    for id in 4..10 {
        append_shell(&tree, id, None, MILLIMETRES_PER_METRE, LIMITS, &mut mesh).unwrap();
    }
    let volume: f64 = mesh
        .triangles
        .iter()
        .map(|t| {
            let p: Vec<[f64; 3]> = t
                .iter()
                .map(|&i| mesh.positions[usize::try_from(i).unwrap()])
                .collect();
            let cross = [
                p[1][1] * p[2][2] - p[1][2] * p[2][1],
                p[1][2] * p[2][0] - p[1][0] * p[2][2],
                p[1][0] * p[2][1] - p[1][1] * p[2][0],
            ];
            (p[0][0] * cross[0] + p[0][1] * cross[1] + p[0][2] * cross[2]) / 6.0
        })
        .sum();
    assert!((volume - 1000.0).abs() < 1e-3, "{volume}");
}

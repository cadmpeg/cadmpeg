// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::topology::Face;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::polyhedron;

use super::joined_groups;

/// Three unit squares in a row on `z = 0`: A, B and C, where A and B share an
/// edge, B and C share an edge, and A and C share nothing; and a fourth
/// square D that meets C at the corner `(3, 1, 0)` only.
fn strip() -> CadIr {
    polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, 1.0, 0.0],
            [3.0, 1.0, 0.0],
            [4.0, 1.0, 0.0],
            [4.0, 2.0, 0.0],
            [3.0, 2.0, 0.0],
        ],
        &[
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[7, 8, 9, 10],
        ],
    )
    .expect("a strip of squares")
}

fn names(ir: &CadIr, groups: &[Vec<&Face>]) -> Vec<Vec<usize>> {
    groups
        .iter()
        .map(|group| {
            group
                .iter()
                .map(|face| {
                    ir.geometry
                        .faces
                        .iter()
                        .position(|candidate| candidate.id == face.id)
                        .expect("a face of the strip")
                })
                .collect()
        })
        .collect()
}

#[test]
fn faces_that_an_edge_joins_are_one_group() {
    let ir = strip();
    let faces: Vec<&Face> = ir.geometry.faces.iter().take(3).collect();
    assert_eq!(names(&ir, &joined_groups(&ir, &faces)), [vec![0, 1, 2]]);
}

#[test]
fn faces_that_nothing_joins_are_groups_in_face_order() {
    let ir = strip();
    let faces = vec![&ir.geometry.faces[2], &ir.geometry.faces[0]];
    assert_eq!(names(&ir, &joined_groups(&ir, &faces)), [vec![2], vec![0]]);
}

#[test]
fn faces_that_a_vertex_joins_are_one_group() {
    let ir = strip();
    let faces = vec![&ir.geometry.faces[2], &ir.geometry.faces[3]];
    assert_eq!(names(&ir, &joined_groups(&ir, &faces)), [vec![2, 3]]);
}

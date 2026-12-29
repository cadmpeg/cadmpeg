// SPDX-License-Identifier: Apache-2.0
use super::one_face_nodes::{bound, operand, with_node, Node};
use super::{index_of_loops, FaceRecipeIndex};

/// Two tetrahedra that meet along edge 10, from vertex 1 to vertex 2.
fn joined_tetrahedra() -> FaceRecipeIndex {
    index_of_loops(
        &[
            (10, 1, 2),
            (11, 2, 3),
            (12, 3, 1),
            (13, 1, 4),
            (14, 2, 4),
            (15, 3, 4),
            (21, 2, 5),
            (22, 5, 1),
            (23, 1, 6),
            (24, 2, 6),
            (25, 5, 6),
        ],
        &[
            (100, &[10, 11, 12]),
            (101, &[10, 13, 14]),
            (102, &[11, 14, 15]),
            (103, &[12, 15, 13]),
            (200, &[10, 21, 22]),
            (201, &[10, 23, 24]),
            (202, &[21, 24, 25]),
            (203, &[22, 25, 23]),
        ],
    )
}

const LANES: [&[i64]; 8] = [
    &[100],
    &[101],
    &[102],
    &[103],
    &[200],
    &[201],
    &[202],
    &[203],
];

/// The faces around vertex 1 and around vertex 2.
const START: &[i32] = &[0, 3, 1, 4, 7, 5];
const END: &[i32] = &[0, 2, 1, 4, 6, 5];

/// The nodes of the edges 10, 11 and 12 of face 100.
const NODES: [Node<'_>; 3] = [
    (&[0, 1, 4, 5], &[START, END]),
    (&[0, 2], &[END, &[0, 2, 3]]),
    (&[0, 3], &[&[0, 2, 3], START]),
];

#[test]
fn a_node_with_four_faces_binds_the_edge_that_they_share() {
    let index = joined_tetrahedra();
    for first in [&[0, 1, 4, 5], &[5, 0, 4, 1]] {
        let nodes = with_node(&NODES, 0, (first, &[END, START]));
        assert_eq!(bound(&index, &operand(&LANES, &nodes)), Some(100));
    }
}

#[test]
fn a_node_with_four_faces_refuses_other_faces_and_clauses() {
    let index = joined_tetrahedra();
    let wrong: [Node<'_>; 5] = [
        (&[0, 1, 4, 4], &[START, END]),
        (&[0, 1, 4, 6], &[START, END]),
        (&[0, 1, 4, 5], &[START, START]),
        (&[0, 1, 4, 5], &[&[0, 3, 1, 4, 7], END]),
        (&[0, 1, 4, 5], &[&[0, 1, 3, 4, 7, 5], END]),
    ];
    for node in wrong {
        assert_eq!(
            bound(&index, &operand(&LANES, &with_node(&NODES, 0, node))),
            None,
            "{node:?}"
        );
    }
}

#[test]
fn a_node_with_four_faces_refuses_an_edge_of_two_faces() {
    let index = joined_tetrahedra();
    let nodes = with_node(&NODES, 1, (&[0, 2, 1, 4], &[END, &[0, 2, 3, 1]]));
    assert_eq!(bound(&index, &operand(&LANES, &nodes)), None);
}

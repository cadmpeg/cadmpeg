// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

use super::{edge_ref, index_of_loops, topology_with_inner_loop, FaceRecipeIndex};
use crate::test_support::history::{four_face_bounded_operand, unlocated_recipe_reference};

pub(super) type Node<'a> = (&'a [i32], &'a [&'a [i32]]);

const EDGES: &[(i64, i64, i64)] = &[
    (10, 1, 2),
    (11, 2, 3),
    (12, 3, 1),
    (13, 1, 4),
    (14, 2, 4),
    (15, 3, 4),
];

const CLOSED_FACE_NODES: [Node<'_>; 3] = [
    (&[0, 1], &[&[0, 1, 3], &[0, 1, 2]]),
    (&[0, 2], &[&[0, 1, 2], &[0, 2, 3]]),
    (&[0, 3], &[&[0, 2, 3], &[0, 1, 3]]),
];

const SLIT_NODES: [Node<'_>; 4] = [
    (&[0, 1], &[&[0, 0, 3, 1], &[0, 1, 2]]),
    (&[0, 2], &[&[0, 1, 2], &[0, 2, 3]]),
    (&[0, 3], &[&[0, 2, 3], &[0, 0, 3, 1]]),
    (&[0], &[&[0, 0, 3, 1], &[0]]),
];

/// An operand whose prefix operand `n` names the faces `lanes[n]`, with one
/// node for each entry of `nodes`: the faces that it names and its clauses.
pub(super) fn operand(lanes: &[&[i64]], nodes: &[Node<'_>]) -> DesignFaceOperand {
    let mut operand = four_face_bounded_operand();
    operand.recipe_references = (0..)
        .zip(lanes)
        .map(|(ordinal, faces)| {
            let mut reference = unlocated_recipe_reference(1, &format!("face{ordinal}"), 7, faces);
            reference.selector_offset = ordinal;
            reference.token_offset = ordinal;
            reference.design_reference_offset = ordinal;
            reference
        })
        .collect();
    operand.recipe_nodes.clear();
    let count = |length: usize| i32::try_from(length).unwrap();
    let mut program = vec![0, -1, count(nodes.len())];
    for (faces, clauses) in nodes {
        program.extend([-1, -1, count(faces.len())]);
        program.extend(faces.iter().flat_map(|&face| [face, -1]));
        program.extend([count(clauses.len()), -1]);
        for clause in *clauses {
            program.push(count(clause.len()));
            program.extend(clause.iter().flat_map(|&face| [face, -1]));
            program.extend([0, 0, -1]);
        }
    }
    operand.recipe_program = program;
    operand
}

pub(super) fn bound(index: &FaceRecipeIndex, operand: &DesignFaceOperand) -> Option<i64> {
    assert!(FaceRecipeIndex::reads(operand));
    index
        .resolve_boundary_program(
            operand,
            &WorkBudget::new(super::super::MAX_FACE_RECIPE_MATCH_WORK),
        )
        .unwrap()
}

pub(super) fn with_node<'a>(nodes: &[Node<'a>], at: usize, node: Node<'a>) -> Vec<Node<'a>> {
    let mut nodes = nodes.to_vec();
    nodes[at] = node;
    nodes
}

/// A tetrahedron whose face 100 has a loop that runs along edge 20 and back.
fn slit_tetrahedron() -> FaceRecipeIndex {
    let mut edges = EDGES.to_vec();
    edges.push((20, 1, 5));
    index_of_loops(
        &edges,
        &[
            (100, &[10, 11, 12, 20, 20]),
            (101, &[10, 13, 14]),
            (102, &[11, 14, 15]),
            (103, &[12, 15, 13]),
        ],
    )
}

#[test]
fn a_node_with_one_face_binds_the_edge_that_a_loop_runs_along_twice() {
    let index = slit_tetrahedron();
    let lanes: [&[i64]; 4] = [&[100], &[101], &[102], &[103]];
    assert_eq!(bound(&index, &operand(&lanes, &SLIT_NODES)), Some(100));
    let mut first = SLIT_NODES;
    first.rotate_right(1);
    assert_eq!(bound(&index, &operand(&lanes, &first)), Some(100));
    assert_eq!(bound(&index, &operand(&lanes, &SLIT_NODES[1..])), None);
    let wrong: [Node<'_>; 4] = [
        (&[0], &[&[0, 0, 3, 1], &[0, 0]]),
        (&[0], &[&[0, 3, 0, 1], &[0]]),
        (&[0], &[&[0, 0, 3, 1]]),
        (&[1], &[&[0, 0, 3, 1], &[0]]),
    ];
    for node in wrong {
        assert_eq!(
            bound(&index, &operand(&lanes, &with_node(&SLIT_NODES, 3, node))),
            None,
            "{node:?}"
        );
    }
}

#[test]
fn a_node_with_one_face_refuses_an_edge_of_two_faces() {
    let index = index_of_loops(
        EDGES,
        &[
            (100, &[10, 11, 12]),
            (101, &[10, 13, 14]),
            (102, &[11, 14, 15]),
            (103, &[12, 15, 13]),
        ],
    );
    let nodes = with_node(&CLOSED_FACE_NODES, 2, (&[0], &[&[0, 2, 3], &[0, 1, 3]]));
    let lanes: [&[i64]; 4] = [&[100], &[101], &[102], &[103]];
    assert_eq!(bound(&index, &operand(&lanes, &nodes)), None);
}

#[test]
fn both_clauses_of_a_node_with_one_face_hold_the_apex_of_a_cone() {
    let mut topology = topology_with_inner_loop();
    topology.faces = vec![100, 101, 102, 103].into();
    let index = FaceRecipeIndex::new(&topology);
    let lanes: [&[i64]; 4] = [&[100], &[101], &[102], &[103]];
    let mut nodes = CLOSED_FACE_NODES.to_vec();
    nodes.push((&[0], &[&[0], &[0]]));
    assert_eq!(bound(&index, &operand(&lanes, &nodes)), Some(100));
    let nodes = with_node(&nodes, 3, (&[0], &[&[0], &[0, 0]]));
    assert_eq!(bound(&index, &operand(&lanes, &nodes)), None);
}

#[test]
fn a_clause_of_a_node_with_one_face_names_an_edge_at_its_vertex() {
    let index = slit_tetrahedron();
    let lanes: [&[i64]; 4] = [&[100], &[101], &[102], &[103]];
    for (edge, face) in [(13, Some(100)), (14, None)] {
        let mut operand = operand(&lanes, &SLIT_NODES);
        operand.recipe_references.push(edge_ref(4, edge));
        let at = operand.recipe_program.len() - 9;
        assert_eq!(operand.recipe_program[at..at + 3], [0, 0, -1]);
        operand.recipe_program.splice(
            at..at + 3,
            [1, 4, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1, -1],
        );
        assert_eq!(bound(&index, &operand), face);
    }
}

#[test]
fn a_fan_goes_round_the_closed_edge_that_the_edge_in_one_face_reaches() {
    let mut edges = EDGES.to_vec();
    edges.extend([(20, 1, 5), (21, 5, 5)]);
    let index = index_of_loops(
        &edges,
        &[
            (100, &[10, 11, 12, 20, 21, 20]),
            (101, &[10, 13, 14]),
            (102, &[11, 14, 15]),
            (103, &[12, 15, 13]),
            (104, &[21]),
        ],
    );
    let lanes: [&[i64]; 5] = [&[100], &[101], &[102], &[103], &[104]];
    let mut nodes = with_node(&SLIT_NODES, 3, (&[0], &[&[0, 0, 3, 1], &[0, 4, 0]]));
    nodes.push((&[0, 4], &[&[0, 0, 4]]));
    assert_eq!(bound(&index, &operand(&lanes, &nodes)), Some(100));
    let nodes = with_node(&nodes, 3, (&[0], &[&[0, 0, 3, 1], &[0, 0]]));
    assert_eq!(bound(&index, &operand(&lanes, &nodes)), None);
}

#[test]
fn two_faces_that_all_nodes_bind_give_no_face() {
    let mut edges = EDGES.to_vec();
    edges.push((20, 1, 5));
    let twin = edges
        .iter()
        .map(|(edge, start, end)| (edge + 20, start + 10, end + 10))
        .collect::<Vec<_>>();
    edges.extend(twin);
    let index = index_of_loops(
        &edges,
        &[
            (100, &[10, 11, 12, 20, 20]),
            (101, &[10, 13, 14]),
            (102, &[11, 14, 15]),
            (103, &[12, 15, 13]),
            (110, &[30, 31, 32, 40, 40]),
            (111, &[30, 33, 34]),
            (112, &[31, 34, 35]),
            (113, &[32, 35, 33]),
        ],
    );
    let one: [&[i64]; 4] = [&[100], &[101], &[102], &[103]];
    let both: [&[i64]; 4] = [&[100, 110], &[101, 111], &[102, 112], &[103, 113]];
    assert_eq!(bound(&index, &operand(&one, &SLIT_NODES)), Some(100));
    assert_eq!(bound(&index, &operand(&both, &SLIT_NODES)), None);
}
